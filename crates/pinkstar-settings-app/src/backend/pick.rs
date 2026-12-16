// SPDX-License-Identifier: LicenseRef-MOL-1.0
//! Lets the user pick a file with the dialog of the desktop portal. Blocks
//! while the dialog is open; runs on the worker.

use std::collections::HashMap;
use std::path::PathBuf;

use futures_util::StreamExt;
use pinkstar_i18n::tr;
use zbus::{OwnedObjectPath, OwnedVariant, Variant};

const DEST: &str = "org.freedesktop.portal.Desktop";
const PATH: &str = "/org/freedesktop/portal/desktop";
const CHOOSER: &str = "org.freedesktop.portal.FileChooser";
const REQUEST: &str = "org.freedesktop.portal.Request";

type Response = (u32, HashMap<String, OwnedVariant>);

/// `None` when the user closed the dialog.
pub fn file(title: &str, filter: &str, patterns: &[&str]) -> Result<Option<PathBuf>, String> {
    let call = zbus::block_on(async {
        let conn = zbus::Connection::session().await?;
        // The answer may come before the call returns, so its signal is
        // awaited under the path the portal derives from our name.
        let token = format!("pinkstar_{}", std::process::id());
        let sender = conn
            .unique_name()
            .map(|n| n.trim_start_matches(':').replace('.', "_"))
            .unwrap_or_default();
        let path = format!("{PATH}/request/{sender}/{token}");
        let request = zbus::Proxy::new(&conn, DEST, path.as_str(), REQUEST).await?;
        let mut answers = request.receive_signal("Response").await?;
        let globs: Vec<(u32, &str)> = patterns.iter().map(|p| (0u32, *p)).collect();
        let options: HashMap<&str, Variant<'_>> = HashMap::from([
            ("handle_token", Variant::from(token.as_str())),
            ("filters", Variant::from(vec![(filter, globs)])),
        ]);
        let chooser = zbus::Proxy::new(&conn, DEST, PATH, CHOOSER).await?;
        let _: OwnedObjectPath = chooser.call("OpenFile", &("", title, options)).await?;
        match answers.next().await {
            Some(m) => m.body().deserialize::<Response>(),
            None => Ok((2, HashMap::new())),
        }
    });
    match call {
        Ok((0, results)) => {
            let uris = results
                .get("uris")
                .and_then(|v| Vec::<String>::try_from(v.clone()).ok())
                .unwrap_or_default();
            Ok(uris.first().and_then(|u| pinkstar_xdg::uri::uri_to_path(u)))
        }
        Ok((1, _)) => Ok(None),
        Ok(_) => Err(tr("Der Dateidialog ließ sich nicht öffnen.").into()),
        Err(e) => {
            tracing::info!("file dialog: {e}");
            Err(tr("Der Dateidialog ließ sich nicht öffnen.").into())
        }
    }
}
