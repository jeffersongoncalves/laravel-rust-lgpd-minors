use laravel::db::AnyTransaction;

pub async fn migrate(tx: &mut AnyTransaction<'_>) -> laravel::Result<()> {
    tx.schema()
        .create("lgpd_age_assurances", |table| {
            table.id();
            table.string("subject_type");
            table.string("subject_id");
            table.string("band").length(20);
            table.string("method").length(30);
            table.string("provider").nullable();
            table.timestamp("assured_at");
            table.timestamp("expires_at").nullable();
            table.timestamp("created_at");
            table.timestamp("updated_at");
            table.index(["subject_type", "subject_id"]);
        })
        .await?;
    tx.schema()
        .create("lgpd_guardian_links", |table| {
            table.id();
            table.string("minor_type");
            table.string("minor_id");
            table.string("guardian_type");
            table.string("guardian_id");
            table.string("relationship").nullable();
            table.timestamp("verified_at").nullable();
            table.timestamp("revoked_at").nullable();
            table.timestamp("created_at");
            table.timestamp("updated_at");
            table.index(["minor_type", "minor_id"]);
            table.index(["guardian_type", "guardian_id"]);
        })
        .await?;
    tx.schema()
        .create("lgpd_minor_suspensions", |table| {
            table.id();
            table.string("subject_type");
            table.string("subject_id");
            table.text("reason");
            table.text("appeal").nullable();
            table.timestamp("appealed_at").nullable();
            table.string("outcome").length(10).nullable();
            table.text("decision").nullable();
            table.timestamp("resolved_at").nullable();
            table.timestamp("created_at");
            table.timestamp("updated_at");
            table.index(["subject_type", "subject_id"]);
        })
        .await
}
