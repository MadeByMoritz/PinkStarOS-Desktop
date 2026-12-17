// SPDX-License-Identifier: LicenseRef-MOL-1.0
//! Asks GeoClue for the place, once, and lets go of it again.

use std::time::{Duration, Instant};

use zbus::{Connection, OwnedObjectPath, OwnedVariant, Variant};

use crate::zones::Place;

const NAME: &str = "org.freedesktop.GeoClue2";
const MANAGER: &str = "org.freedesktop.GeoClue2.Manager";
const MANAGER_PATH: &str = "/org/freedesktop/GeoClue2/Manager";
const CLIENT: &str = "org.freedesktop.GeoClue2.Client";
const LOCATION: &str = "org.freedesktop.GeoClue2.Location";
const PROPERTIES: &str = "org.freedesktop.DBus.Properties";
/// Its name in the configuration of GeoClue, see `packaging/timezone`.
const ID: &str = "orbit-timezone";
/// "City": the street is nobody's business.
const ACCURACY: u32 = 4;
/// Good enough to stop waiting for something better, in metres.
const GOOD: f64 = 25_000.0;
const FIRST: Duration = Duration::from_secs(60);
const EVERY: Duration = Duration::from_millis(500);
const BETTER: Duration = Duration::from_secs(15);

async fn get(
    conn: &Connection,
    path: &str,
    interface: &str,
    name: &str,
) -> zbus::Result<OwnedVariant> {
    let body = (interface, name);
    conn.call_method(Some(NAME), path, Some(PROPERTIES), "Get", &body)
        .await?
        .body()
        .deserialize()
}

async fn number(conn: &Connection, path: &str, name: &str) -> zbus::Result<f64> {
    match &*get(conn, path, LOCATION, name).await? {
        Variant::F64(v) => Ok(*v),
        _ => Err(zbus::Error::InvalidReply),
    }
}

async fn read(conn: &Connection, path: &str) -> zbus::Result<Place> {
    Ok(Place {
        latitude: number(conn, path, "Latitude").await?,
        longitude: number(conn, path, "Longitude").await?,
        accuracy: number(conn, path, "Accuracy").await?,
    })
}

async fn set(conn: &Connection, client: &str, name: &str, value: Variant<'_>) -> zbus::Result<()> {
    let body = (CLIENT, name, value);
    conn.call_method(Some(NAME), client, Some(PROPERTIES), "Set", &body)
        .await
        .map(drop)
}

/// The best place that comes in time.
fn wait(conn: &Connection, client: &str) -> zbus::Result<Option<Place>> {
    let mut best: Option<Place> = None;
    let mut last = String::from("/");
    let mut until = Instant::now() + FIRST;
    while Instant::now() < until {
        std::thread::sleep(EVERY);
        let path = zbus::block_on(async {
            match &*get(conn, client, CLIENT, "Location").await? {
                Variant::ObjectPath(p) => Ok(p.to_string()),
                _ => Err(zbus::Error::InvalidReply),
            }
        })?;
        if path == last {
            continue;
        }
        let place = zbus::block_on(read(conn, &path))?;
        last = path;
        if best.is_none() {
            until = Instant::now() + BETTER;
        }
        if best.is_none_or(|b| place.accuracy < b.accuracy) {
            best = Some(place);
        }
        if place.accuracy <= GOOD {
            break;
        }
    }
    Ok(best)
}

/// Where the computer is, or `None` if the service does not find out.
/// Blocks for up to a minute and a bit.
pub fn find() -> zbus::Result<Option<Place>> {
    // A connection of its own: closing it also ends what is left behind.
    let conn = zbus::block_on(Connection::system())?;
    let client: OwnedObjectPath = zbus::block_on(async {
        let reply = conn
            .call_method(Some(NAME), MANAGER_PATH, Some(MANAGER), "CreateClient", &())
            .await?;
        reply.body().deserialize()
    })?;
    let found = (|| {
        zbus::block_on(async {
            set(&conn, client.as_str(), "DesktopId", ID.into()).await?;
            set(
                &conn,
                client.as_str(),
                "RequestedAccuracyLevel",
                ACCURACY.into(),
            )
            .await
        })?;
        zbus::block_on(conn.call_method(Some(NAME), client.as_str(), Some(CLIENT), "Start", &()))?;
        wait(&conn, client.as_str())
    })();
    let done = zbus::block_on(conn.call_method(
        Some(NAME),
        MANAGER_PATH,
        Some(MANAGER),
        "DeleteClient",
        &(&client,),
    ));
    if let Err(e) = done {
        tracing::debug!(error = %e, "the location client stays");
    }
    found
}
