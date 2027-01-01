//! The UniFi console in a settings backup.

use serde::{Deserialize, Serialize};
use sqlx::PgConnection;
use uuid::Uuid;

use super::{file_error, reason};
use crate::api::unifi::{console_url, load, parse_fingerprint};
use crate::error::ApiError;
use crate::models::UnifiConfig;
use crate::state::AppCtx;

#[derive(Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct BackupUnifi {
    pub api_host: String,
    /// `None` when it couldn't be decrypted or was left out; importing then keeps the key stored for the same console
    pub api_key: Option<String>,
    site_name: Option<String>,
    enabled: bool,
    polling_interval_seconds: i32,
    trust_self_signed_cert: bool,
    tls_fingerprint: Option<String>,
}

pub(super) async fn export(ctx: &AppCtx, secrets: bool) -> anyhow::Result<Option<BackupUnifi>> {
    Ok(load(ctx).await?.map(|c| BackupUnifi {
        api_key: if secrets { ctx.creds.try_unprotect(&c.encrypted_api_key) } else { None },
        api_host: c.api_host,
        site_name: c.site_name,
        enabled: c.enabled,
        polling_interval_seconds: c.polling_interval_seconds,
        trust_self_signed_cert: c.trust_self_signed_cert,
        tls_fingerprint: c.tls_fingerprint,
    }))
}

impl BackupUnifi {
    pub(super) fn checked(mut self) -> Result<BackupUnifi, ApiError> {
        let bad = |e: ApiError| file_error(&format!("The UniFi console in the backup isn't valid. {}", reason(&e)));
        self.api_host = console_url(&self.api_host).map_err(bad)?;
        self.tls_fingerprint = match self.tls_fingerprint.as_deref() {
            Some(fp) if self.trust_self_signed_cert => parse_fingerprint(fp).map_err(bad)?,
            _ => None,
        };
        let too_long = |v: &str, max: usize| v.chars().count() > max;
        if too_long(&self.api_host, 500) || self.site_name.as_deref().is_some_and(|s| too_long(s, 100)) || self.api_key.as_ref().is_some_and(|k| k.len() > 200) {
            return Err(file_error("The UniFi console in the backup isn't valid. Its address, site or API key is too long."));
        }
        self.polling_interval_seconds = self.polling_interval_seconds.clamp(10, 86_400);
        Ok(self)
    }

    /// Replaces the console here. The caller tests the connection once this is committed.
    pub(super) async fn save(&self, tx: &mut PgConnection, ctx: &AppCtx) -> Result<UnifiConfig, ApiError> {
        let here = sqlx::query_as::<_, UnifiConfig>(r#"SELECT * FROM "UnifiConfigs" LIMIT 1 FOR UPDATE"#).fetch_optional(&mut *tx).await?;
        let encrypted_api_key = match (&self.api_key, &here) {
            (Some(key), _) => ctx.creds.protect(key),
            (None, Some(c)) => {
                // The key stored here goes only to the console it was entered for, and never under trust on first use
                let was_protected = c.tls_fingerprint.is_some() || !c.trust_self_signed_cert;
                let unconfirmed = self.trust_self_signed_cert && self.tls_fingerprint.is_none();
                let moves = !c.api_host.eq_ignore_ascii_case(&self.api_host) || was_protected && unconfirmed;
                if moves && !ctx.creds.unprotect(&c.encrypted_api_key).is_empty() {
                    return Err(file_error(
                        "The backup has another UniFi console or certificate setting, but not its API key. Change the UniFi settings to match the backup first, then import it again.",
                    ));
                }
                c.encrypted_api_key.clone()
            }
            (None, None) => ctx.creds.protect(""),
        };
        Ok(sqlx::query_as(
            r#"INSERT INTO "UnifiConfigs" ("Id","ApiHost","EncryptedApiKey","SiteName","Enabled","TrustSelfSignedCert","TlsFingerprint","PollingIntervalSeconds","ConnectionStatus","CreatedAt")
               VALUES ($1,$2,$3,$4,$5,$6,$7,$8,'Pending',now())
               ON CONFLICT ("Id") DO UPDATE SET "ApiHost"=EXCLUDED."ApiHost","EncryptedApiKey"=EXCLUDED."EncryptedApiKey","SiteName"=EXCLUDED."SiteName",
                 "Enabled"=EXCLUDED."Enabled","TrustSelfSignedCert"=EXCLUDED."TrustSelfSignedCert","TlsFingerprint"=EXCLUDED."TlsFingerprint",
                 "PollingIntervalSeconds"=EXCLUDED."PollingIntervalSeconds","ConnectionStatus"=EXCLUDED."ConnectionStatus"
               RETURNING *"#,
        )
        .bind(here.map_or_else(Uuid::new_v4, |c| c.id))
        .bind(&self.api_host)
        .bind(encrypted_api_key)
        .bind(&self.site_name)
        .bind(self.enabled)
        .bind(self.trust_self_signed_cert)
        .bind(&self.tls_fingerprint)
        .bind(self.polling_interval_seconds)
        .fetch_one(&mut *tx)
        .await?)
    }
}
