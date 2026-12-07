//! Children and adolescents online (ECA Digital, Lei 15.211/2025, Decreto 12.880/2026) for
//! Laravel for Rust: keep an age band instead of the birth date, from age assurance results that
//! expire; treat users with no result as minors when the product is likely accessed by them;
//! link accounts of children and young adolescents to a guardian; allow profiling only for
//! reliably verified adults; suspend accounts with an appeal; and guard routes with
//! [`EnsureVerifiedAdult`] and [`BlockSuspended`].

use std::marker::PhantomData;

use laravel::auth::Authenticatable;
use laravel::config::{Config, Env};
use laravel::console::clap;
use laravel::container::Registrar;
use laravel::db::{self, col};
use laravel::foundation::ServiceProvider;
use laravel::http::{IntoResponse, Middleware, Next, Redirect, Request, Response};
use laravel::model::{create, model, update};
use laravel::time::{Span, Timestamp, ToSpan, tz::TimeZone};
use laravel_rust_privacy::Subject;
use serde_json::json;

/// Age range kept instead of the birth date (Decreto 12.880/2026, art. 25, § 1).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AgeBand {
    /// Under 12: a child (ECA, art. 2).
    Child,
    /// 12 to 16: linked to a guardian (Lei 15.211/2025, art. 24).
    YoungAdolescent,
    /// 17.
    Adolescent,
    Adult,
    Unknown,
}

impl AgeBand {
    #[must_use]
    pub fn from_age(age: u32) -> Self {
        match age {
            0..12 => Self::Child,
            12..=16 => Self::YoungAdolescent,
            17 => Self::Adolescent,
            _ => Self::Adult,
        }
    }

    #[must_use]
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Child => "child",
            Self::YoungAdolescent => "young_adolescent",
            Self::Adolescent => "adolescent",
            Self::Adult => "adult",
            Self::Unknown => "unknown",
        }
    }

    #[must_use]
    pub fn parse(value: &str) -> Self {
        [
            Self::Child,
            Self::YoungAdolescent,
            Self::Adolescent,
            Self::Adult,
        ]
        .into_iter()
        .find(|band| band.as_str() == value)
        .unwrap_or(Self::Unknown)
    }

    #[must_use]
    pub fn is_minor(self) -> bool {
        matches!(self, Self::Child | Self::YoungAdolescent | Self::Adolescent)
    }

    /// "Até 16 anos", read inclusively (the more protective reading).
    #[must_use]
    pub fn needs_guardian(self) -> bool {
        matches!(self, Self::Child | Self::YoungAdolescent)
    }

    /// Higher = more protective: picks the band when results diverge (art. 25, § 4).
    #[must_use]
    pub fn protection(self) -> u8 {
        match self {
            Self::Child => 4,
            Self::YoungAdolescent => 3,
            Self::Adolescent => 2,
            Self::Adult => 1,
            Self::Unknown => 0,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AssuranceMethod {
    /// Never enough for adult-only content (Lei 15.211/2025, art. 9, § 1).
    SelfDeclaration,
    /// Age signal from the operating system (Decreto 12.880/2026, art. 26).
    OsSignal,
    /// Age signal from the app store (Decreto 12.880/2026, art. 26).
    StoreSignal,
    Document,
    FacialEstimation,
    VerifiableCredential,
    /// Age stated by a linked, verified guardian.
    Guardian,
}

impl AssuranceMethod {
    #[must_use]
    pub fn as_str(self) -> &'static str {
        match self {
            Self::SelfDeclaration => "self_declaration",
            Self::OsSignal => "os_signal",
            Self::StoreSignal => "store_signal",
            Self::Document => "document",
            Self::FacialEstimation => "facial_estimation",
            Self::VerifiableCredential => "verifiable_credential",
            Self::Guardian => "guardian",
        }
    }
}

/// Package config. Change it with `config.section_mut::<MinorsConfig>()` in the app.
#[derive(Debug, Clone)]
pub struct MinorsConfig {
    /// Methods that count as reliable verification (art. 9, § 1). Never self-declaration.
    pub reliable_methods: Vec<AssuranceMethod>,
    /// How long a result stays valid, per method (`None` = forever). Expired results are
    /// ignored, so users are asked again as they grow up.
    pub valid_for: Vec<(AssuranceMethod, Option<Span>)>,
    /// `LGPD_MINORS_LIKELY_ACCESS`, default true: the product is likely accessed by minors
    /// (art. 1), so users with no age result are treated as minors where it matters.
    pub likely_access: bool,
    /// `LGPD_MINORS_VERIFY_URL`: where [`EnsureVerifiedAdult`] sends users; unset = 403.
    pub verify_url: Option<String>,
}

impl Default for MinorsConfig {
    fn default() -> Self {
        use AssuranceMethod as M;
        Self {
            reliable_methods: vec![
                M::OsSignal,
                M::StoreSignal,
                M::Document,
                M::FacialEstimation,
                M::VerifiableCredential,
            ],
            valid_for: vec![
                (M::SelfDeclaration, Some(1.year())),
                (M::OsSignal, Some(30.days())),
                (M::StoreSignal, Some(30.days())),
                (M::Document, Some(1.year())),
                (M::FacialEstimation, Some(1.year())),
                (M::VerifiableCredential, Some(1.year())),
                (M::Guardian, Some(1.year())),
            ],
            likely_access: true,
            verify_url: None,
        }
    }
}

fn config() -> MinorsConfig {
    laravel::config::config().section::<MinorsConfig>().clone()
}

#[model(table = "lgpd_age_assurances")]
pub struct AgeAssurance {
    pub id: i64,
    pub subject_type: String,
    pub subject_id: String,
    pub band: String,
    pub method: String,
    pub provider: Option<String>,
    pub assured_at: Timestamp,
    pub expires_at: Option<Timestamp>,
    pub created_at: Timestamp,
    pub updated_at: Timestamp,
}

#[model(table = "lgpd_guardian_links")]
pub struct GuardianLink {
    pub id: i64,
    pub minor_type: String,
    pub minor_id: String,
    pub guardian_type: String,
    pub guardian_id: String,
    pub relationship: Option<String>,
    pub verified_at: Option<Timestamp>,
    pub revoked_at: Option<Timestamp>,
    pub created_at: Timestamp,
    pub updated_at: Timestamp,
}

impl GuardianLink {
    #[must_use]
    pub fn is_active(&self) -> bool {
        self.verified_at.is_some() && self.revoked_at.is_none()
    }

    /// # Errors
    ///
    /// When the update fails.
    pub async fn verify(&mut self) -> laravel::Result<()> {
        update!(self {
            verified_at: Some(Timestamp::now())
        })
        .await
    }

    /// # Errors
    ///
    /// When the update fails.
    pub async fn revoke(&mut self) -> laravel::Result<()> {
        update!(self {
            revoked_at: Some(Timestamp::now())
        })
        .await
    }
}

pub const LIFTED: &str = "lifted";
pub const UPHELD: &str = "upheld";

#[model(table = "lgpd_minor_suspensions")]
pub struct Suspension {
    pub id: i64,
    pub subject_type: String,
    pub subject_id: String,
    pub reason: String,
    pub appeal: Option<String>,
    pub appealed_at: Option<Timestamp>,
    /// [`LIFTED`], [`UPHELD`] or `None` while undecided.
    pub outcome: Option<String>,
    pub decision: Option<String>,
    pub resolved_at: Option<Timestamp>,
    pub created_at: Timestamp,
    pub updated_at: Timestamp,
}

impl Suspension {
    #[must_use]
    pub fn is_in_force(&self) -> bool {
        self.outcome.as_deref() != Some(LIFTED)
    }

    #[must_use]
    pub fn awaits_decision(&self) -> bool {
        self.appealed_at.is_some() && self.resolved_at.is_none()
    }

    /// # Errors
    ///
    /// When already decided, or the update fails.
    pub async fn file_appeal(&mut self, text: &str) -> laravel::Result<()> {
        if self.resolved_at.is_some() {
            return Err(laravel::Error::msg("This suspension was already decided."));
        }
        update!(self {
            appeal: Some(text.to_owned()),
            appealed_at: Some(Timestamp::now())
        })
        .await
    }

    /// # Errors
    ///
    /// When the update fails.
    pub async fn lift(&mut self, decision: Option<&str>) -> laravel::Result<()> {
        self.resolve(LIFTED, decision).await
    }

    /// # Errors
    ///
    /// When the update fails.
    pub async fn uphold(&mut self, decision: Option<&str>) -> laravel::Result<()> {
        self.resolve(UPHELD, decision).await
    }

    async fn resolve(&mut self, outcome: &str, decision: Option<&str>) -> laravel::Result<()> {
        update!(self {
            outcome: Some(outcome.to_owned()),
            decision: decision.map(str::to_owned),
            resolved_at: Some(Timestamp::now()),
        })
        .await
    }
}

/// Record an age assurance result.
///
/// # Errors
///
/// When the insert fails.
pub async fn assure(
    subject: &Subject,
    band: AgeBand,
    method: AssuranceMethod,
    provider: Option<&str>,
) -> laravel::Result<AgeAssurance> {
    let valid_for = config()
        .valid_for
        .iter()
        .find(|(m, _)| *m == method)
        .and_then(|(_, span)| *span);
    let expires_at = match valid_for {
        Some(span) => Some(
            Timestamp::now()
                .to_zoned_datetime(TimeZone::UTC)
                .checked_add(span)?
                .timestamp(),
        ),
        None => None,
    };
    create!(AgeAssurance {
        subject_type: subject.kind.clone(),
        subject_id: subject.id.clone(),
        band: band.as_str(),
        method: method.as_str(),
        provider: provider.map(str::to_owned),
        assured_at: Timestamp::now(),
        expires_at,
    })
    .await
}

/// The subject's band and whether it comes from a reliable method. Reliable results win over
/// self-declared ones; among them, the most protective band.
async fn decide(subject: Option<&Subject>) -> laravel::Result<(AgeBand, bool)> {
    let Some(subject) = subject else {
        return Ok((AgeBand::Unknown, false));
    };
    let now = Timestamp::now();
    let valid: Vec<AgeAssurance> = AgeAssurance::query()
        .filter(
            AgeAssurance::subject_type.eq(subject.kind.as_str())
                & AgeAssurance::subject_id.eq(subject.id.as_str()),
        )
        .get()
        .await?
        .into_iter()
        .filter(|a| a.expires_at.is_none_or(|at| at > now))
        .collect();
    let reliable_methods: Vec<&str> = config()
        .reliable_methods
        .iter()
        .map(|m| m.as_str())
        .collect();
    let reliable: Vec<&AgeAssurance> = valid
        .iter()
        .filter(|a| reliable_methods.contains(&a.method.as_str()))
        .collect();
    let counted: Vec<&AgeAssurance> = if reliable.is_empty() {
        valid.iter().collect()
    } else {
        reliable.clone()
    };
    let band = counted
        .iter()
        .map(|a| AgeBand::parse(&a.band))
        .max_by_key(|band| band.protection())
        .unwrap_or(AgeBand::Unknown);
    Ok((band, !reliable.is_empty()))
}

/// # Errors
///
/// When the query fails.
pub async fn band(subject: Option<&Subject>) -> laravel::Result<AgeBand> {
    Ok(decide(subject).await?.0)
}

/// A reliable method says adult.
///
/// # Errors
///
/// When the query fails.
pub async fn is_verified_adult(subject: Option<&Subject>) -> laravel::Result<bool> {
    let (band, reliable) = decide(subject).await?;
    Ok(reliable && band == AgeBand::Adult)
}

/// A minor, or unknown when the product is likely accessed by minors.
///
/// # Errors
///
/// When the query fails.
pub async fn treat_as_minor(subject: Option<&Subject>) -> laravel::Result<bool> {
    let band = band(subject).await?;
    Ok(band.is_minor() || (band == AgeBand::Unknown && config().likely_access))
}

/// Profiling and targeted ads: only for reliably verified adults (art. 22).
///
/// # Errors
///
/// When the query fails.
pub async fn allows_profiling(subject: Option<&Subject>) -> laravel::Result<bool> {
    is_verified_adult(subject).await
}

/// A child or young adolescent without an active guardian link.
///
/// # Errors
///
/// When the query fails.
pub async fn needs_guardian(subject: &Subject) -> laravel::Result<bool> {
    Ok(band(Some(subject)).await?.needs_guardian() && !has_guardian(subject).await?)
}

/// Whether the subject may turn off the protective defaults: not treated as a minor, or with a guardian.
///
/// # Errors
///
/// When the query fails.
pub async fn can_lower_protection(subject: Option<&Subject>) -> laravel::Result<bool> {
    let Some(subject) = subject else {
        return Ok(false);
    };
    Ok(!treat_as_minor(Some(subject)).await? || has_guardian(subject).await?)
}

fn active_links(minor: &Subject) -> db::Condition {
    GuardianLink::minor_type.eq(minor.kind.as_str())
        & GuardianLink::minor_id.eq(minor.id.as_str())
        & col("verified_at").is_not_null()
        & col("revoked_at").is_null()
}

/// # Errors
///
/// When the query fails.
pub async fn has_guardian(minor: &Subject) -> laravel::Result<bool> {
    GuardianLink::query()
        .filter(active_links(minor))
        .exists()
        .await
}

/// Link a minor to a guardian. Only a `verified` link counts (or call [`GuardianLink::verify`]).
///
/// # Errors
///
/// When the insert fails.
pub async fn link(
    minor: &Subject,
    guardian: &Subject,
    relationship: Option<&str>,
    verified: bool,
) -> laravel::Result<GuardianLink> {
    create!(GuardianLink {
        minor_type: minor.kind.clone(),
        minor_id: minor.id.clone(),
        guardian_type: guardian.kind.clone(),
        guardian_id: guardian.id.clone(),
        relationship: relationship.map(str::to_owned),
        verified_at: verified.then(Timestamp::now),
        revoked_at: None::<Timestamp>,
    })
    .await
}

/// The minor's active guardians.
///
/// # Errors
///
/// When the query fails.
pub async fn guardians(minor: &Subject) -> laravel::Result<Vec<Subject>> {
    Ok(GuardianLink::query()
        .filter(active_links(minor))
        .get()
        .await?
        .into_iter()
        .map(|link| Subject::new(link.guardian_type, link.guardian_id))
        .collect())
}

/// Suspend an account (art. 24: accounts of minors under 16 not linked to a guardian...).
///
/// # Errors
///
/// When the insert fails.
pub async fn suspend(subject: &Subject, reason: &str) -> laravel::Result<Suspension> {
    create!(Suspension {
        subject_type: subject.kind.clone(),
        subject_id: subject.id.clone(),
        reason: reason,
        appeal: None::<String>,
        appealed_at: None::<Timestamp>,
        outcome: None::<String>,
        decision: None::<String>,
        resolved_at: None::<Timestamp>,
    })
    .await
}

/// The latest suspension in force.
///
/// # Errors
///
/// When the query fails.
pub async fn suspension(subject: Option<&Subject>) -> laravel::Result<Option<Suspension>> {
    let Some(subject) = subject else {
        return Ok(None);
    };
    Suspension::query()
        .filter(
            Suspension::subject_type.eq(subject.kind.as_str())
                & Suspension::subject_id.eq(subject.id.as_str())
                & db::any([col("outcome").is_null(), col("outcome").ne(LIFTED)]),
        )
        .order_by(Suspension::id.desc())
        .first()
        .await
}

/// # Errors
///
/// When the query fails.
pub async fn is_suspended(subject: Option<&Subject>) -> laravel::Result<bool> {
    Ok(suspension(subject).await?.is_some())
}

/// Subjects with a valid age result who need a guardian and have none.
///
/// # Errors
///
/// When a query fails.
pub async fn missing_guardian() -> laravel::Result<Vec<Subject>> {
    let now = Timestamp::now();
    let mut subjects: Vec<Subject> = Vec::new();
    for assurance in AgeAssurance::query()
        .order_by(AgeAssurance::id.asc())
        .get()
        .await?
    {
        let subject = Subject::new(assurance.subject_type, assurance.subject_id);
        if assurance.expires_at.is_none_or(|at| at > now) && !subjects.contains(&subject) {
            subjects.push(subject);
        }
    }
    let mut missing = Vec::new();
    for subject in subjects {
        if needs_guardian(&subject).await? {
            missing.push(subject);
        }
    }
    Ok(missing)
}

/// Appealed suspensions not decided yet, oldest appeal first.
///
/// # Errors
///
/// When the query fails.
pub async fn awaiting_decision() -> laravel::Result<Vec<Suspension>> {
    Suspension::query()
        .filter(col("appealed_at").is_not_null() & col("resolved_at").is_null())
        .order_by(Suspension::appealed_at.asc())
        .get()
        .await
}

async fn user_subject<U: Authenticatable>(request: &Request) -> laravel::Result<Option<Subject>> {
    Ok(request.user::<U>().await?.as_ref().map(Subject::of))
}

/// Lets only reliably verified adults through: the others go to `LGPD_MINORS_VERIFY_URL`, or get a 403.
pub struct EnsureVerifiedAdult<U>(PhantomData<fn() -> U>);

impl<U> EnsureVerifiedAdult<U> {
    #[must_use]
    pub const fn new() -> Self {
        Self(PhantomData)
    }
}

impl<U> Default for EnsureVerifiedAdult<U> {
    fn default() -> Self {
        Self::new()
    }
}

impl<U> Clone for EnsureVerifiedAdult<U> {
    fn clone(&self) -> Self {
        Self::new()
    }
}

impl<U: Authenticatable> Middleware for EnsureVerifiedAdult<U> {
    async fn handle(&self, request: Request, next: Next) -> laravel::Result<Response> {
        if is_verified_adult(user_subject::<U>(&request).await?.as_ref()).await? {
            return Ok(next.run(request).await);
        }
        let wants_json = request
            .header("accept")
            .is_some_and(|accept| accept.contains("json"));
        match config().verify_url {
            Some(url) if !wants_json => Ok(Redirect::to(url).into_response()),
            _ => Err(laravel::abort_with(403, "Age verification required.")),
        }
    }
}

/// Blocks suspended accounts with a 403.
pub struct BlockSuspended<U>(PhantomData<fn() -> U>);

impl<U> BlockSuspended<U> {
    #[must_use]
    pub const fn new() -> Self {
        Self(PhantomData)
    }
}

impl<U> Default for BlockSuspended<U> {
    fn default() -> Self {
        Self::new()
    }
}

impl<U> Clone for BlockSuspended<U> {
    fn clone(&self) -> Self {
        Self::new()
    }
}

impl<U: Authenticatable> Middleware for BlockSuspended<U> {
    async fn handle(&self, request: Request, next: Next) -> laravel::Result<Response> {
        if is_suspended(user_subject::<U>(&request).await?.as_ref()).await? {
            return Err(laravel::abort_with(
                403,
                "This account is suspended. You can appeal the decision.",
            ));
        }
        Ok(next.run(request).await)
    }
}

/// `lgpd:minors [--json]`: minors missing a guardian and appeals awaiting a decision.
#[derive(clap::Parser)]
#[command(
    name = "lgpd:minors",
    about = "List minors missing a guardian and suspension appeals awaiting a decision"
)]
pub struct MinorsCommand {
    #[arg(long)]
    json: bool,
}

#[laravel::console::command]
impl MinorsCommand {
    async fn handle(self) -> laravel::Result<()> {
        let missing = missing_guardian().await?;
        let appeals = awaiting_decision().await?;
        if self.json {
            let appeals: Vec<_> = appeals
                .iter()
                .map(|s| json!({ "id": s.id, "type": s.subject_type, "subject_id": s.subject_id, "appealed_at": s.appealed_at.map(|at| at.to_string()) }))
                .collect();
            println!(
                "{:#}",
                json!({ "missing_guardian": missing, "appeals": appeals })
            );
            return Ok(());
        }
        println!("{} minor(s) without a linked guardian.", missing.len());
        for subject in &missing {
            println!("  {}#{}", subject.kind, subject.id);
        }
        println!("{} appeal(s) awaiting a decision.", appeals.len());
        for suspension in &appeals {
            println!(
                "  #{} {}#{}",
                suspension.id, suspension.subject_type, suspension.subject_id
            );
        }
        Ok(())
    }
}

/// Registers the migration and `lgpd:minors`.
pub struct LgpdMinorsServiceProvider;

impl ServiceProvider for LgpdMinorsServiceProvider {
    fn config(&self, config: &mut Config, env: &Env) {
        config.set(MinorsConfig {
            likely_access: env.get("LGPD_MINORS_LIKELY_ACCESS").unwrap_or(true),
            verify_url: env
                .get::<String>("LGPD_MINORS_VERIFY_URL")
                .filter(|url| !url.is_empty()),
            ..MinorsConfig::default()
        });
    }

    fn register(&self, app: &mut Registrar) {
        app.migrations().add(migrations());
        app.commands().add::<MinorsCommand>();
    }
}

laravel::db::migrations!(fn migrations = "database/migrations");
