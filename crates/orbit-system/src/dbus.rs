// SPDX-License-Identifier: LicenseRef-MOL-1.0
//! D-Bus helpers shared by the client modules: connecting, calling,
//! property bags, an ObjectManager mirror and the service supervisor that
//! turns name owner changes into availability.

use std::{
    collections::{BTreeMap, HashMap},
    future::Future,
    time::Duration,
};

use futures_util::{future::Either, StreamExt};
use zbus::{
    message::Type as MsgType, proxy::MethodFlags, Connection, MatchRule, Message, MessageStream,
    OwnedObjectPath, OwnedVariant, Variant,
};

use crate::Bus;

/// Upper bound for a method call; a hung service must not stall a task
/// forever. Interactive calls (polkit) get more time for the user.
const CALL_TIMEOUT: Duration = Duration::from_secs(25);
const QUICK_TIMEOUT: Duration = Duration::from_secs(3);

pub(crate) const DBUS_NAME: &str = "org.freedesktop.DBus";
pub(crate) const DBUS_PATH: &str = "/org/freedesktop/DBus";
pub(crate) const PROPS_IFACE: &str = "org.freedesktop.DBus.Properties";
pub(crate) const OM_IFACE: &str = "org.freedesktop.DBus.ObjectManager";

pub(crate) async fn connect(bus: &Bus) -> Option<Connection> {
    let builder = match bus {
        Bus::System => zbus::conn::Builder::system(),
        Bus::Session => zbus::conn::Builder::session(),
        Bus::Address(a) => zbus::conn::Builder::address(a.as_str()),
        Bus::None => return None,
    };
    match builder.build().await {
        Ok(c) => Some(c),
        Err(e) => {
            tracing::info!(?bus, error = %e, "bus not reachable, its modules stay unavailable");
            None
        }
    }
}

/// Calls a method and deserializes the reply body.
pub(crate) async fn call<B, R>(
    conn: &Connection,
    dest: &str,
    path: &str,
    iface: &str,
    method: &str,
    body: &B,
) -> zbus::Result<R>
where
    B: serde::Serialize + zbus::DynamicType,
    R: for<'d> zbus::wire::DynamicDeserialize<'d>,
{
    call_flags(conn, dest, path, iface, method, body, false).await
}

/// Like [`call`] with a short time limit, for peers that are ordinary
/// applications (tray items) and may hang.
pub(crate) async fn call_quick<B, R>(
    conn: &Connection,
    dest: &str,
    path: &str,
    iface: &str,
    method: &str,
    body: &B,
) -> zbus::Result<R>
where
    B: serde::Serialize + zbus::DynamicType,
    R: for<'d> zbus::wire::DynamicDeserialize<'d>,
{
    call_limit(
        conn,
        dest,
        path,
        iface,
        method,
        body,
        MethodFlags::empty(),
        QUICK_TIMEOUT,
    )
    .await
}

/// Like [`call`], but allows polkit to ask the user for a password.
pub(crate) async fn call_interactive<B, R>(
    conn: &Connection,
    dest: &str,
    path: &str,
    iface: &str,
    method: &str,
    body: &B,
) -> zbus::Result<R>
where
    B: serde::Serialize + zbus::DynamicType,
    R: for<'d> zbus::wire::DynamicDeserialize<'d>,
{
    call_flags(conn, dest, path, iface, method, body, true).await
}

async fn call_flags<B, R>(
    conn: &Connection,
    dest: &str,
    path: &str,
    iface: &str,
    method: &str,
    body: &B,
    interactive: bool,
) -> zbus::Result<R>
where
    B: serde::Serialize + zbus::DynamicType,
    R: for<'d> zbus::wire::DynamicDeserialize<'d>,
{
    let (flags, limit) = if interactive {
        (MethodFlags::ALLOW_INTERACTIVE_AUTH, CALL_TIMEOUT * 12)
    } else {
        (MethodFlags::empty(), CALL_TIMEOUT)
    };
    call_limit(conn, dest, path, iface, method, body, flags, limit).await
}

#[allow(clippy::too_many_arguments)]
async fn call_limit<B, R>(
    conn: &Connection,
    dest: &str,
    path: &str,
    iface: &str,
    method: &str,
    body: &B,
    flags: MethodFlags,
    limit: Duration,
) -> zbus::Result<R>
where
    B: serde::Serialize + zbus::DynamicType,
    R: for<'d> zbus::wire::DynamicDeserialize<'d>,
{
    let proxy: zbus::Proxy<'_> = zbus::proxy::Builder::new(conn)
        .destination(dest)
        .path(path)
        .interface(iface)
        .cache_properties(zbus::proxy::CacheProperties::No)
        .build()
        .await?;
    let rt = zruntime::SharedRuntime::current()?;
    match rt
        .timeout(limit, proxy.call_with_flags::<_, B, R>(method, flags, body))
        .await
    {
        Ok(Ok(Some(r))) => Ok(r),
        Ok(Ok(None)) => Err(zbus::Error::InvalidReply),
        Ok(Err(e)) => Err(e),
        Err(_) => Err(zbus::Error::InputOutput(std::sync::Arc::new(
            std::io::Error::from(std::io::ErrorKind::TimedOut),
        ))),
    }
}

/// `org.freedesktop.DBus.Properties.GetAll`.
pub(crate) async fn get_all(
    conn: &Connection,
    dest: &str,
    path: &str,
    iface: &str,
) -> zbus::Result<Props> {
    let map: HashMap<String, OwnedVariant> =
        call(conn, dest, path, PROPS_IFACE, "GetAll", &iface).await?;
    Ok(Props(map))
}

/// `org.freedesktop.DBus.Properties.Set`.
pub(crate) async fn set_property(
    conn: &Connection,
    dest: &str,
    path: &str,
    iface: &str,
    name: &str,
    value: Variant<'_>,
    interactive: bool,
) -> zbus::Result<()> {
    call_flags::<_, ()>(
        conn,
        dest,
        path,
        PROPS_IFACE,
        "Set",
        &(iface, name, value),
        interactive,
    )
    .await
}

/// Stream of every signal sent by one connection (a unique name), so one
/// match rule covers all objects of a service.
pub(crate) async fn signals_from(conn: &Connection, sender: &str) -> zbus::Result<MessageStream> {
    let rule = MatchRule::builder()
        .msg_type(MsgType::Signal)
        .sender(sender)
        .build()?;
    MessageStream::for_match_rule(rule, conn, None).await
}

/// Interface, member and path of a signal, if it is one.
pub(crate) fn signal_parts(msg: &Message) -> Option<(String, String, String)> {
    let header = msg.header();
    if header.message_type() != MsgType::Signal {
        return None;
    }
    Some((
        header.interface()?.to_string(),
        header.member()?.to_string(),
        header.path()?.to_string(),
    ))
}

/// Strips nested variants.
pub(crate) fn inner<'a, 'b>(v: &'a Variant<'b>) -> &'a Variant<'b> {
    match v {
        Variant::Variant(b) => inner(b),
        other => other,
    }
}

pub(crate) fn v_str(v: &Variant<'_>) -> Option<String> {
    match inner(v) {
        Variant::Str(s) => Some(s.as_str().to_owned()),
        Variant::ObjectPath(p) => Some(p.as_str().to_owned()),
        Variant::Signature(s) => Some(s.to_string()),
        _ => None,
    }
}

pub(crate) fn v_bool(v: &Variant<'_>) -> Option<bool> {
    match inner(v) {
        Variant::Bool(b) => Some(*b),
        _ => None,
    }
}

pub(crate) fn v_i64(v: &Variant<'_>) -> Option<i64> {
    match inner(v) {
        Variant::U8(n) => Some(i64::from(*n)),
        Variant::I16(n) => Some(i64::from(*n)),
        Variant::U16(n) => Some(i64::from(*n)),
        Variant::I32(n) => Some(i64::from(*n)),
        Variant::U32(n) => Some(i64::from(*n)),
        Variant::I64(n) => Some(*n),
        Variant::U64(n) => i64::try_from(*n).ok(),
        _ => None,
    }
}

pub(crate) fn v_f64(v: &Variant<'_>) -> Option<f64> {
    match inner(v) {
        Variant::F64(f) => Some(*f),
        other => v_i64(other).map(|n| n as f64),
    }
}

pub(crate) fn v_array<'a, 'b>(v: &'a Variant<'b>) -> &'a [Variant<'b>] {
    match inner(v) {
        Variant::Array(a) => a.inner(),
        _ => &[],
    }
}

pub(crate) fn v_strs(v: &Variant<'_>) -> Vec<String> {
    v_array(v).iter().filter_map(v_str).collect()
}

pub(crate) fn v_bytes(v: &Variant<'_>) -> Vec<u8> {
    v_array(v)
        .iter()
        .filter_map(|b| match b {
            Variant::U8(x) => Some(*x),
            _ => None,
        })
        .collect()
}

/// Entries of a string-keyed dictionary (`a{sv}` and friends).
pub(crate) fn v_dict<'a, 'b>(v: &'a Variant<'b>) -> Vec<(String, &'a Variant<'b>)> {
    match inner(v) {
        Variant::Dict(d) => d
            .iter()
            .filter_map(|(k, val)| v_str(k).map(|k| (k, val)))
            .collect(),
        _ => Vec::new(),
    }
}

/// Fields of a struct value.
pub(crate) fn v_fields<'a, 'b>(v: &'a Variant<'b>) -> &'a [Variant<'b>] {
    match inner(v) {
        Variant::Structure(s) => s.fields(),
        _ => &[],
    }
}

/// The properties of one interface of one object.
#[derive(Clone, Debug, Default)]
pub(crate) struct Props(pub(crate) HashMap<String, OwnedVariant>);

impl Props {
    pub(crate) fn get(&self, key: &str) -> Option<&Variant<'static>> {
        self.0.get(key).map(|v| &**v)
    }
    pub(crate) fn str(&self, key: &str) -> Option<String> {
        self.get(key).and_then(v_str)
    }
    pub(crate) fn string(&self, key: &str) -> String {
        self.str(key).unwrap_or_default()
    }
    pub(crate) fn bool(&self, key: &str) -> bool {
        self.get(key).and_then(v_bool).unwrap_or(false)
    }
    pub(crate) fn i64(&self, key: &str) -> Option<i64> {
        self.get(key).and_then(v_i64)
    }
    pub(crate) fn u32(&self, key: &str) -> u32 {
        self.i64(key)
            .and_then(|n| u32::try_from(n).ok())
            .unwrap_or(0)
    }
    pub(crate) fn f64(&self, key: &str) -> Option<f64> {
        self.get(key).and_then(v_f64)
    }
    pub(crate) fn path(&self, key: &str) -> Option<String> {
        self.str(key).filter(|p| p != "/")
    }
    pub(crate) fn strs(&self, key: &str) -> Vec<String> {
        self.get(key).map(v_strs).unwrap_or_default()
    }
    pub(crate) fn bytes(&self, key: &str) -> Vec<u8> {
        self.get(key).map(v_bytes).unwrap_or_default()
    }
    pub(crate) fn merge(&mut self, changed: HashMap<String, OwnedVariant>, invalidated: &[String]) {
        for key in invalidated {
            self.0.remove(key);
        }
        self.0.extend(changed);
    }
}

/// Mirror of a service's objects as reported by ObjectManager and
/// PropertiesChanged. Paths are kept sorted so snapshots built from it have a
/// stable order.
#[derive(Clone, Debug, Default)]
pub(crate) struct ObjectCache {
    pub(crate) objects: BTreeMap<String, HashMap<String, Props>>,
}

type ManagedObjects = HashMap<OwnedObjectPath, HashMap<String, HashMap<String, OwnedVariant>>>;

impl ObjectCache {
    pub(crate) fn from_managed(objects: ManagedObjects) -> Self {
        let mut cache = Self::default();
        for (path, ifaces) in objects {
            cache.add(path.as_str(), ifaces);
        }
        cache
    }

    pub(crate) fn add(
        &mut self,
        path: &str,
        ifaces: HashMap<String, HashMap<String, OwnedVariant>>,
    ) {
        let entry = self.objects.entry(path.to_owned()).or_default();
        for (iface, props) in ifaces {
            entry.entry(iface).or_default().merge(props, &[]);
        }
    }

    pub(crate) fn remove(&mut self, path: &str, ifaces: &[String]) {
        if let Some(entry) = self.objects.get_mut(path) {
            for iface in ifaces {
                entry.remove(iface);
            }
            if entry.is_empty() {
                self.objects.remove(path);
            }
        }
    }

    /// Applies PropertiesChanged. Unknown objects are ignored so a late
    /// signal for a removed object does not resurrect it.
    pub(crate) fn changed(
        &mut self,
        path: &str,
        iface: &str,
        changed: HashMap<String, OwnedVariant>,
        invalidated: &[String],
    ) -> bool {
        match self.objects.get_mut(path).and_then(|o| o.get_mut(iface)) {
            Some(props) => {
                props.merge(changed, invalidated);
                true
            }
            None => false,
        }
    }

    pub(crate) fn get(&self, path: &str, iface: &str) -> Option<&Props> {
        self.objects.get(path)?.get(iface)
    }

    /// All objects carrying `iface`, in path order.
    pub(crate) fn with_iface<'a>(
        &'a self,
        iface: &'a str,
    ) -> impl Iterator<Item = (&'a str, &'a Props)> + 'a {
        self.objects
            .iter()
            .filter_map(move |(p, ifaces)| ifaces.get(iface).map(|props| (p.as_str(), props)))
    }

    /// Applies an ObjectManager or Properties signal. Returns true if the
    /// cache changed.
    pub(crate) fn apply_signal(&mut self, msg: &Message) -> bool {
        let Some((iface, member, path)) = signal_parts(msg) else {
            return false;
        };
        let body = msg.body();
        match (iface.as_str(), member.as_str()) {
            (OM_IFACE, "InterfacesAdded") => {
                type Added = (
                    OwnedObjectPath,
                    HashMap<String, HashMap<String, OwnedVariant>>,
                );
                match body.deserialize::<Added>() {
                    Ok((obj, ifaces)) => {
                        self.add(obj.as_str(), ifaces);
                        true
                    }
                    Err(_) => false,
                }
            }
            (OM_IFACE, "InterfacesRemoved") => {
                match body.deserialize::<(OwnedObjectPath, Vec<String>)>() {
                    Ok((obj, ifaces)) => {
                        self.remove(obj.as_str(), &ifaces);
                        true
                    }
                    Err(_) => false,
                }
            }
            (PROPS_IFACE, "PropertiesChanged") => {
                type Changed = (String, HashMap<String, OwnedVariant>, Vec<String>);
                match body.deserialize::<Changed>() {
                    Ok((target, changed, invalidated)) => {
                        self.changed(&path, &target, changed, &invalidated)
                    }
                    Err(_) => false,
                }
            }
            _ => false,
        }
    }
}

/// Fetches all objects of an ObjectManager.
pub(crate) async fn managed_objects(
    conn: &Connection,
    dest: &str,
    path: &str,
) -> zbus::Result<ObjectCache> {
    let objects: ManagedObjects =
        call(conn, dest, path, OM_IFACE, "GetManagedObjects", &()).await?;
    Ok(ObjectCache::from_managed(objects))
}

/// Fetches one object's properties and keeps `apply` informed about every
/// change until the owner's signal stream ends.
pub(crate) async fn watch_props(
    conn: &Connection,
    owner: &str,
    dest: &str,
    path: &str,
    iface: &str,
    mut apply: impl FnMut(&Props),
) -> zbus::Result<()> {
    let mut signals = signals_from(conn, owner).await?;
    let mut props = get_all(conn, dest, path, iface).await?;
    apply(&props);
    while let Some(msg) = signals.next().await {
        let msg = msg?;
        let Some((sig_iface, member, sig_path)) = signal_parts(&msg) else {
            continue;
        };
        if sig_iface != PROPS_IFACE || member != "PropertiesChanged" || sig_path != path {
            continue;
        }
        type Changed = (String, HashMap<String, OwnedVariant>, Vec<String>);
        if let Ok((target, changed, invalidated)) = msg.body().deserialize::<Changed>() {
            if target == iface {
                props.merge(changed, &invalidated);
                apply(&props);
            }
        }
    }
    Ok(())
}

/// Whether the bus starts a service on demand when its name is called.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Activation {
    /// Only use a service that is already running.
    Never,
    /// Request startup and invalidate stale state on disconnect.
    Start,
    /// Services such as timedated run on demand and quit when idle. Start
    /// them once for the first snapshot, keep the snapshot while they are
    /// gone and refresh when they come back.
    OnDemand,
}

type OwnerChanges = futures_util::stream::SelectAll<MessageStream>;

/// Stream of NameOwnerChanged for the given names. One rule per name keeps
/// the bus from sending us every owner change on the bus.
async fn owner_changes(conn: &Connection, names: &[&str]) -> zbus::Result<OwnerChanges> {
    let mut streams = Vec::new();
    for name in names {
        let rule = MatchRule::builder()
            .msg_type(MsgType::Signal)
            .sender(DBUS_NAME)
            .interface(DBUS_NAME)
            .member("NameOwnerChanged")
            .arg(0, *name)
            .build()?;
        streams.push(MessageStream::for_match_rule(rule, conn, None).await?);
    }
    Ok(futures_util::stream::select_all(streams))
}

/// Current owner of `name`, without starting it.
pub(crate) async fn name_owner(conn: &Connection, name: &str) -> Option<String> {
    call::<_, String>(conn, DBUS_NAME, DBUS_PATH, DBUS_NAME, "GetNameOwner", &name)
        .await
        .ok()
}

pub(crate) async fn start_service(conn: &Connection, name: &str) -> bool {
    call::<_, u32>(
        conn,
        DBUS_NAME,
        DBUS_PATH,
        DBUS_NAME,
        "StartServiceByName",
        &(name, 0u32),
    )
    .await
    .is_ok()
}

/// Runs `run` whenever one of `names` (in order of preference) has an owner,
/// and `on_down` when none has. `run` gets the chosen name and the owner's
/// unique name; it is cancelled when that owner goes away or a preferred
/// name appears. A `run` that fails is not retried until the owner changes,
/// which avoids busy loops against a broken service.
pub(crate) async fn supervise<F, Fut>(
    conn: Connection,
    names: &'static [&'static str],
    activation: Activation,
    mut on_down: impl FnMut() + Send,
    mut run: F,
) where
    F: FnMut(Connection, &'static str, String) -> Fut + Send,
    Fut: Future<Output = zbus::Result<()>> + Send,
{
    let mut changes = match owner_changes(&conn, names).await {
        Ok(s) => s,
        Err(e) => {
            tracing::warn!(error = %e, "cannot watch bus names");
            on_down();
            return;
        }
    };
    let mut first = true;
    loop {
        let mut current = None;
        for name in names {
            if let Some(owner) = name_owner(&conn, name).await {
                current = Some((*name, owner));
                break;
            }
        }
        if current.is_none() && first && activation != Activation::Never {
            for name in names {
                if start_service(&conn, name).await {
                    if let Some(owner) = name_owner(&conn, name).await {
                        current = Some((*name, owner));
                        break;
                    }
                }
            }
        }
        match current {
            None => {
                if first || activation != Activation::OnDemand {
                    on_down();
                }
                first = false;
                if changes.next().await.is_none() {
                    return;
                }
            }
            Some((name, owner)) => {
                first = false;
                let lost = wait_owner_change(&mut changes, names, name, &owner);
                let work = run(conn.clone(), name, owner.clone());
                futures_util::pin_mut!(lost, work);
                match futures_util::future::select(work, lost).await {
                    Either::Left((result, lost)) => {
                        if let Err(e) = result {
                            tracing::warn!(service = name, error = %e, "service watch failed");
                            if activation != Activation::OnDemand {
                                on_down();
                            }
                        }
                        if !lost.await {
                            return;
                        }
                    }
                    Either::Right((alive, _)) => {
                        if !alive {
                            return;
                        }
                    }
                }
                if activation != Activation::OnDemand {
                    on_down();
                }
            }
        }
    }
}

/// Resolves once `name` loses `owner` or a name earlier in `names` gets an
/// owner. Returns false if the stream ended (connection closed).
async fn wait_owner_change(
    changes: &mut OwnerChanges,
    names: &[&str],
    name: &str,
    owner: &str,
) -> bool {
    let rank = names.iter().position(|n| *n == name).unwrap_or(names.len());
    while let Some(msg) = changes.next().await {
        let Ok(msg) = msg else { continue };
        let Ok((changed, _old, new)) = msg.body().deserialize::<(String, String, String)>() else {
            continue;
        };
        if changed == name && new != owner {
            return true;
        }
        let better = names
            .iter()
            .position(|n| *n == changed)
            .is_some_and(|r| r < rank);
        if better && !new.is_empty() {
            return true;
        }
    }
    false
}

#[cfg(test)]
mod tests {
    use super::*;

    fn props(pairs: &[(&str, Variant<'static>)]) -> HashMap<String, OwnedVariant> {
        pairs
            .iter()
            .filter_map(|(k, v)| OwnedVariant::try_from(v).ok().map(|v| ((*k).to_owned(), v)))
            .collect()
    }

    #[test]
    fn cache_tracks_objects_and_changes() {
        let mut cache = ObjectCache::default();
        let mut ifaces = HashMap::new();
        ifaces.insert(
            "a.B".to_owned(),
            props(&[("Name", Variant::from("x")), ("N", Variant::from(3u32))]),
        );
        cache.add("/o/1", ifaces);
        assert_eq!(
            cache.get("/o/1", "a.B").and_then(|p| p.str("Name")),
            Some("x".into())
        );
        assert!(cache.changed(
            "/o/1",
            "a.B",
            props(&[("Name", Variant::from("y"))]),
            &["N".into()]
        ));
        let p = cache.get("/o/1", "a.B").cloned().unwrap_or_default();
        assert_eq!(p.str("Name"), Some("y".into()));
        assert_eq!(p.i64("N"), None);
        assert!(!cache.changed("/o/2", "a.B", HashMap::new(), &[]));
        cache.remove("/o/1", &["a.B".into()]);
        assert!(cache.objects.is_empty());
    }

    #[test]
    fn variant_helpers_unwrap_nesting() {
        let v = Variant::new(Variant::from(42u32));
        assert_eq!(v_i64(&v), Some(42));
        assert_eq!(v_f64(&Variant::from(1.5f64)), Some(1.5));
        let arr = Variant::from(vec!["a", "b"]);
        assert_eq!(v_strs(&arr), vec!["a".to_owned(), "b".to_owned()]);
        let bytes = Variant::from(vec![1u8, 2, 3]);
        assert_eq!(v_bytes(&bytes), vec![1, 2, 3]);
        assert_eq!(v_bool(&Variant::from(true)), Some(true));
        assert_eq!(v_str(&Variant::from(7u32)), None);
    }
}
