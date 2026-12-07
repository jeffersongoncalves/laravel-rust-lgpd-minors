use laravel::config::Env;
use laravel::testing::prelude::*;
use laravel_rust_lgpd_minors::{
    AgeBand, AssuranceMethod, LgpdMinorsServiceProvider, allows_profiling, assure,
    awaiting_decision, band, can_lower_protection, guardians, is_suspended, is_verified_adult,
    link, missing_guardian, needs_guardian, suspend, treat_as_minor,
};
use laravel_rust_privacy::Subject;

fn app() -> Application {
    Application::configure()
        .replace_env(Env::from_iter([
            ("APP_ENV", "testing"),
            (
                "APP_KEY",
                "base64:AAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA=",
            ),
            ("DB_CONNECTION", "primary"),
            ("DATABASE_URL", "sqlite::memory:"),
        ]))
        .with_providers(|providers| {
            providers.add(LgpdMinorsServiceProvider);
        })
        .refresh_database()
        .create()
}

#[test]
fn bands_from_age() {
    assert_eq!(AgeBand::from_age(11), AgeBand::Child);
    assert_eq!(AgeBand::from_age(16), AgeBand::YoungAdolescent);
    assert_eq!(AgeBand::from_age(17), AgeBand::Adolescent);
    assert_eq!(AgeBand::from_age(18), AgeBand::Adult);
}

#[tokio::test]
async fn age_assurance_guardians_and_suspensions() {
    app()
        .scope(async || {
            let ana = Subject::new("User", 1);
            let mom = Subject::new("User", 2);

            assert_eq!(band(Some(&ana)).await?, AgeBand::Unknown);
            assert!(treat_as_minor(Some(&ana)).await?, "likely access");
            assert!(!can_lower_protection(None).await?);

            assure(&ana, AgeBand::Adult, AssuranceMethod::SelfDeclaration, None).await?;
            assert!(
                !is_verified_adult(Some(&ana)).await?,
                "self-declaration isn't reliable"
            );
            assert!(!allows_profiling(Some(&ana)).await?);

            assure(
                &ana,
                AgeBand::from_age(14),
                AssuranceMethod::Document,
                Some("idwall"),
            )
            .await?;
            assert_eq!(
                band(Some(&ana)).await?,
                AgeBand::YoungAdolescent,
                "reliable result wins"
            );
            assert!(needs_guardian(&ana).await?);
            assert_eq!(missing_guardian().await?, std::slice::from_ref(&ana));

            let mut pending = link(&ana, &mom, Some("mother"), false).await?;
            assert!(needs_guardian(&ana).await?, "unverified link");
            pending.verify().await?;
            assert!(!needs_guardian(&ana).await?);
            assert_eq!(guardians(&ana).await?, std::slice::from_ref(&mom));
            assert!(can_lower_protection(Some(&ana)).await?);
            assert!(missing_guardian().await?.is_empty());

            let mut suspension = suspend(&ana, "No guardian").await?;
            assert!(is_suspended(Some(&ana)).await?);
            suspension.file_appeal("My mother is linked now").await?;
            assert_eq!(awaiting_decision().await?.len(), 1);
            suspension.lift(Some("Guardian verified")).await?;
            assert!(!is_suspended(Some(&ana)).await?);
            assert!(suspension.file_appeal("again").await.is_err());
            Ok::<(), laravel::Error>(())
        })
        .await
        .unwrap();
}
