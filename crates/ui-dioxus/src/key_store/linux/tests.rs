//! The calls of the Linux store, on the wire: a fake Secret Service on a private socket
//! that checks the type of every message. No session bus, no keyring of the user.

use std::path::Path;
use std::sync::{Mutex, MutexGuard, mpsc};
use std::thread::JoinHandle;

use gio::glib::MainLoop;
use gio::{DBusMessage, DBusMessageFlags, DBusMessageType, DBusServer, DBusServerFlags};

use super::*;

/// The unique name of the fake service.
const FAKE: &str = ":1.7";
const LOGIN: &str = "/org/freedesktop/secrets/collection/login";
const SAVED: &str = "/org/freedesktop/secrets/collection/login/1";
const QUESTION: &str = "/org/freedesktop/secrets/prompt/1";

/// What the user does with a question.
#[derive(Clone, Copy, PartialEq)]
enum User {
    Accepts,
    Closes,
    IsAway,
}

struct Keyring {
    user: User,
    /// Whether the service answers on the bus.
    running: bool,
    collection: bool,
    locked: bool,
    value: Option<Vec<u8>>,
    calls: Vec<String>,
}

impl Keyring {
    fn new(user: User) -> Keyring {
        Keyring {
            user,
            running: true,
            collection: true,
            locked: false,
            value: None,
            calls: Vec::new(),
        }
    }

    /// The answer to a call, or the name of its error.
    fn answer(&mut self, method: &str, body: Option<&Variant>) -> Result<Variant, &'static str> {
        let expected = match method {
            "OpenSession" => "(sv)",
            "AddMatch" | "RemoveMatch" | "GetNameOwner" | "ReadAlias" | "Prompt" => "(s)",
            "SearchItems" => "(a{ss})",
            "Unlock" => "(ao)",
            "CreateCollection" => "(a{sv}s)",
            "CreateItem" => "(a{sv}(oayays)b)",
            "GetSecret" => "(o)",
            _ => "()",
        };
        let sent = body.map_or("()", |body| body.type_().as_str());
        assert_eq!(sent, expected, "the arguments of {method}");
        let path = |path: &str| ObjectPath::try_from(path).expect("a path");
        let none = Vec::<ObjectPath>::new;
        let locked = self.locked;
        Ok(match method {
            "OpenSession" if !self.running => {
                return Err("org.freedesktop.DBus.Error.ServiceUnknown");
            }
            "OpenSession" => ("".to_variant(), path("/session/1")).to_variant(),
            "GetNameOwner" => (FAKE,).to_variant(),
            "SearchItems" => {
                let (attributes,) = body
                    .and_then(Variant::get::<(HashMap<String, String>,)>)
                    .expect("the attributes");
                assert_eq!(attributes["service"], "kubetaro");
                assert_eq!(attributes["account"], "assistant-api-key");
                let items = match self.value {
                    Some(_) => vec![path(SAVED)],
                    None => none(),
                };
                if locked {
                    (none(), items).to_variant()
                } else {
                    (items, none()).to_variant()
                }
            }
            "ReadAlias" => (path(if self.collection { LOGIN } else { NOTHING }),).to_variant(),
            "Unlock" if locked => (none(), path(QUESTION)).to_variant(),
            "Unlock" => (vec![path(LOGIN)], path(NOTHING)).to_variant(),
            "CreateCollection" => (path(NOTHING), path(QUESTION)).to_variant(),
            "CreateItem" | "GetSecret" | "Delete" if locked => {
                return Err("org.freedesktop.Secret.Error.IsLocked");
            }
            "CreateItem" => {
                type Secret = (ObjectPath, Vec<u8>, Vec<u8>, String);
                let (properties, secret, replace) = body
                    .and_then(Variant::get::<(HashMap<String, Variant>, Secret, bool)>)
                    .expect("an item");
                assert!(replace);
                assert_eq!(secret.0.as_str(), "/session/1");
                assert!(secret.1.is_empty(), "`plain` takes no parameter");
                let shown = &properties["org.freedesktop.Secret.Item.Label"];
                assert_eq!(shown.str(), Some(LABEL));
                self.value = Some(secret.2);
                (path(SAVED), path(NOTHING)).to_variant()
            }
            "GetSecret" => {
                let value = self.value.clone().unwrap_or_default();
                let secret = (path("/session/1"), Vec::<u8>::new(), value, "text/plain");
                (secret,).to_variant()
            }
            "Delete" => {
                self.value = None;
                (path(NOTHING),).to_variant()
            }
            _ => ().to_variant(),
        })
    }
}

fn hold(keyring: &Mutex<Keyring>) -> MutexGuard<'_, Keyring> {
    keyring
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
}

/// A bus with nothing on it but the fake service, on a thread of its own.
struct FakeBus {
    address: String,
    keyring: Arc<Mutex<Keyring>>,
    serving: MainLoop,
    thread: Option<JoinHandle<()>>,
}

impl Drop for FakeBus {
    fn drop(&mut self) {
        self.serving.quit();
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
    }
}

impl FakeBus {
    fn start(keyring: Keyring) -> FakeBus {
        let keyring = Arc::new(Mutex::new(keyring));
        let context = MainContext::new();
        let serving = MainLoop::new(Some(&context), false);
        let (sender, receiver) = mpsc::channel();
        let thread = std::thread::spawn({
            let (keyring, serving) = (Arc::clone(&keyring), serving.clone());
            move || {
                // The server accepts its clients on the main context it is made in.
                let served = context.with_thread_default(|| {
                    let folder = tempfile::tempdir().expect("a folder");
                    let server = fake_server(folder.path(), &keyring);
                    server.start();
                    let _ = sender.send(server.client_address().to_string());
                    serving.run();
                    server.stop();
                });
                served.expect("the main context of the thread");
            }
        });
        let address = receiver
            .recv_timeout(Duration::from_secs(10))
            .expect("a private bus");
        FakeBus {
            address,
            keyring,
            serving,
            thread: Some(thread),
        }
    }

    fn connect(&self) -> Result<Bus, KeyStoreError> {
        Bus::connect(&self.address, START, Duration::from_millis(300))
    }

    fn called(&self, method: &str) -> usize {
        let keyring = hold(&self.keyring);
        keyring.calls.iter().filter(|call| *call == method).count()
    }
}

/// A bus in `folder` whose clients all speak to `keyring`.
fn fake_server(folder: &Path, keyring: &Arc<Mutex<Keyring>>) -> DBusServer {
    let server = DBusServer::new_sync(
        &format!("unix:path={}", folder.join("bus").display()),
        DBusServerFlags::NONE,
        &gio::dbus_generate_guid(),
        None,
        Cancellable::NONE,
    )
    .expect("a private bus");
    let keyring = Arc::clone(keyring);
    // The server drops, and so closes, a connection nobody keeps.
    let accepted = Mutex::new(Vec::new());
    server.connect_new_connection(move |_, connection| {
        let keyring = Arc::clone(&keyring);
        connection.add_filter(move |connection, message, incoming| {
            if incoming && message.message_type() == DBusMessageType::MethodCall {
                serve(&keyring, connection, message);
                None
            } else {
                Some(message.clone())
            }
        });
        accepted
            .lock()
            .expect("the open connections")
            .push(connection.clone());
        true
    });
    server
}

/// Answers one call, then the question it shows, as the user would.
fn serve(keyring: &Mutex<Keyring>, connection: &DBusConnection, message: &DBusMessage) {
    let method = message.member().map(String::from).unwrap_or_default();
    let mut keyring = hold(keyring);
    keyring.calls.push(method.clone());
    let reply = match keyring.answer(&method, message.body().as_ref()) {
        Ok(body) => {
            let reply = message.new_method_reply();
            reply.set_body(&if method == "Hello" {
                (":1.9",).to_variant()
            } else {
                body
            });
            reply
        }
        Err(name) => message.new_method_error_literal(name, "a text the log must not hold"),
    };
    let send = |message: &DBusMessage| {
        message.set_sender(Some(FAKE));
        connection
            .send_message(message, gio::DBusSendMessageFlags::NONE)
            .expect("sent");
    };
    if !message
        .flags()
        .contains(DBusMessageFlags::NO_REPLY_EXPECTED)
    {
        send(&reply);
    }
    if method == "Prompt" && keyring.user != User::IsAway {
        let closed = keyring.user == User::Closes;
        if !closed {
            keyring.locked = false;
            keyring.collection = true;
        }
        let signal = DBusMessage::new_signal(QUESTION, PROMPT, "Completed");
        signal.set_body(&(closed, "".to_variant()).to_variant());
        send(&signal);
    }
}

fn key(text: &str) -> ApiKey {
    ApiKey::new(text).expect("a valid key")
}

fn read_text(bus: &FakeBus) -> Option<String> {
    let key = keyring::read(&bus.connect().expect("a session")).expect("read");
    key.map(|key| key.expose_to_key_store().to_string())
}

#[test]
fn the_key_goes_to_the_keyring_and_comes_back() {
    let bus = FakeBus::start(Keyring::new(User::Closes));
    assert_eq!(read_text(&bus), None);
    let session = bus.connect().expect("a session");
    assert_eq!(keyring::save(&session, &key("kd-witness-1")), Ok(()));
    assert_eq!(keyring::save(&session, &key("kd-witness-2")), Ok(()));
    assert_eq!(read_text(&bus).as_deref(), Some("kd-witness-2"));
    assert_eq!(keyring::forget(&session), Ok(()));
    assert_eq!(read_text(&bus), None);
    assert_eq!(bus.called("Prompt"), 0, "nothing was asked");
}

#[test]
fn a_locked_keyring_asks_the_user() {
    for (user, expected) in [
        (User::Accepts, Ok(Some("kd-witness".to_string()))),
        (User::Closes, Err(KeyStoreError::Denied)),
        (User::IsAway, Err(KeyStoreError::Denied)),
    ] {
        let bus = FakeBus::start(Keyring {
            locked: true,
            value: Some(b"kd-witness".to_vec()),
            ..Keyring::new(user)
        });
        let read = keyring::read(&bus.connect().expect("a session"));
        let read = read.map(|key| key.map(|key| key.expose_to_key_store().to_string()));
        assert_eq!(read, expected);
        assert_eq!(bus.called("Prompt"), 1);
        // A question nobody answers goes away.
        assert_eq!(bus.called("Dismiss"), usize::from(user == User::IsAway));
    }
}

#[test]
fn a_first_keyring_is_made_with_the_user() {
    let bus = FakeBus::start(Keyring {
        collection: false,
        ..Keyring::new(User::Accepts)
    });
    let session = bus.connect().expect("a session");
    assert_eq!(keyring::save(&session, &key("kd-witness")), Ok(()));
    assert_eq!(bus.called("CreateCollection"), 1);
    assert_eq!(read_text(&bus).as_deref(), Some("kd-witness"));
}

#[test]
fn a_desktop_without_a_keyring_has_no_store() {
    let bus = FakeBus::start(Keyring {
        running: false,
        ..Keyring::new(User::Accepts)
    });
    assert_eq!(bus.connect().err(), Some(KeyStoreError::Unavailable));
    let folder = tempfile::tempdir().expect("a folder");
    let nowhere = format!("unix:path={}", folder.path().join("no-bus").display());
    assert_eq!(
        Bus::connect(&nowhere, START, WAIT_FOR_USER).err(),
        Some(KeyStoreError::Unavailable)
    );
}

/// A bus that accepts the connection and never says a word does not hold the app.
#[test]
fn a_silent_bus_is_given_up() {
    let folder = tempfile::tempdir().expect("a folder");
    let socket = folder.path().join("bus");
    let _silent = std::os::unix::net::UnixListener::bind(&socket).expect("a socket");
    let address = format!("unix:path={}", socket.display());
    assert_eq!(
        Bus::connect(&address, Duration::from_millis(200), WAIT_FOR_USER).err(),
        Some(KeyStoreError::Unavailable)
    );
}

#[test]
fn the_log_gets_the_name_of_an_error_and_not_its_text() {
    let error = |message: &str| Error::new(gio::IOErrorEnum::DbusError, message);
    assert_eq!(
        error_name(&error(
            "GDBus.Error:org.freedesktop.Secret.Error.IsLocked: a text: with a colon"
        )),
        "org.freedesktop.Secret.Error.IsLocked"
    );
    assert_eq!(error_name(&error("anything else")), "not a D-Bus error");
}
