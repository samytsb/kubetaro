//! The keyring of a Linux desktop (GNOME Keyring, KWallet, KeePassXC…), through the Secret
//! Service of its session bus: <https://specifications.freedesktop.org/secret-service/>.
//! The bus is spoken to with `gio`, which GTK already brings.
//!
//! Each operation opens a connection of its own and closes it: the connection GTK shares
//! ends the app when the bus goes away, and a question of the keyring belongs to the
//! connection that asked. The key crosses the bus of the user as it is (the `plain`
//! session of the specification): only the programs of this user can reach that bus, and
//! they can ask an unlocked keyring for the key anyway.
//!
//! `glib::VariantStrIter` is never used: it is unsound in this version (RUSTSEC-2024-0429).

use std::collections::HashMap;
use std::sync::mpsc::{self, RecvTimeoutError};
use std::sync::{Arc, OnceLock};
use std::time::Duration;

use gio::glib::variant::ObjectPath;
use gio::glib::{ControlFlow, Error, MainContext, Priority, ToVariant, Variant};
use gio::prelude::CancellableExt;
use gio::{
    BusType, Cancellable, DBusCallFlags, DBusConnection, DBusConnectionFlags, DBusSignalFlags,
};
use kd_shell::assistant::{
    KEYCHAIN_ACCOUNT, KEYCHAIN_SERVICE, KeyPlace, KeyStoreError, log_key_store_error,
};
use kd_shell::{ApiKey, ApiKeyStore};

use super::keyring::{self, SecretService};

/// The bus name of the Secret Service.
const BUS_NAME: &str = "org.freedesktop.secrets";
/// Its object.
const SERVICE_PATH: &str = "/org/freedesktop/secrets";
const SERVICE: &str = "org.freedesktop.Secret.Service";
const COLLECTION: &str = "org.freedesktop.Secret.Collection";
const ITEM: &str = "org.freedesktop.Secret.Item";
const PROMPT: &str = "org.freedesktop.Secret.Prompt";
/// The path that stands for nothing: no question to ask, no such collection.
const NOTHING: &str = "/";
/// The name of the item in the keyring app of the desktop.
const LABEL: &str = "Kubetaro (API key of the assistant)";

/// How long the bus has to let the app in, then the keyring to start and to answer the
/// first call.
const START: Duration = Duration::from_secs(20);
/// How long the user has to answer a question of the keyring.
const WAIT_FOR_USER: Duration = Duration::from_secs(120);

/// The keyring of the desktop.
#[derive(Debug, Default)]
pub struct KeyringStore;

impl ApiKeyStore for KeyringStore {
    fn read(&self) -> Result<Option<ApiKey>, KeyStoreError> {
        keyring::read(&Bus::open()?)
    }

    fn save(&self, key: &ApiKey) -> Result<(), KeyStoreError> {
        keyring::save(&Bus::open()?, key)
    }

    fn forget(&self) -> Result<(), KeyStoreError> {
        keyring::forget(&Bus::open()?)
    }

    fn place(&self) -> KeyPlace {
        KeyPlace::Keyring
    }
}

/// The attributes the item is found by.
fn attributes() -> HashMap<&'static str, &'static str> {
    HashMap::from([("service", KEYCHAIN_SERVICE), ("account", KEYCHAIN_ACCOUNT)])
}

/// The D-Bus name of an error, for the log. Never its text, which the service writes.
fn error_name(error: &Error) -> &str {
    if error.matches(gio::IOErrorEnum::Cancelled) {
        return "no answer in time";
    }
    error
        .message()
        .strip_prefix("GDBus.Error:")
        .and_then(|rest| rest.split(": ").next())
        .unwrap_or("not a D-Bus error")
}

/// A timeout as D-Bus takes it.
fn millis(timeout: Duration) -> i32 {
    i32::try_from(timeout.as_millis()).unwrap_or(i32::MAX)
}

/// An open session with the Secret Service, on a connection of its own.
struct Bus {
    connection: DBusConnection,
    /// The unique name of the service: the calls and the answers to the questions are
    /// with that process only.
    service: String,
    /// The session the values are read and written in.
    session: ObjectPath,
    /// How long the user has to answer a question.
    wait: Duration,
}

impl Drop for Bus {
    fn drop(&mut self) {
        // The session and a question left open end with the connection.
        let _ = self.connection.close_sync(Cancellable::NONE);
    }
}

/// A failure of `step` that means no keyring answers on this system.
fn absent(step: &'static str) -> impl FnOnce(Error) -> KeyStoreError {
    move |error| {
        log_key_store_error(step, error_name(&error));
        KeyStoreError::Unavailable
    }
}

/// Runs `step`, cancelled after `limit`: GIO puts no limit of its own on finding a bus or
/// on being let in, and a bus that accepts and stays silent would hold the caller forever.
fn within<T>(
    limit: Duration,
    name: &'static str,
    step: impl FnOnce(&Cancellable) -> Result<T, Error>,
) -> Result<T, KeyStoreError> {
    let cancellable = Cancellable::new();
    let late = cancellable.clone();
    let (done, over) = mpsc::channel::<()>();
    let timer = std::thread::Builder::new()
        .name("kd-keyring-timer".to_string())
        .spawn(move || {
            if over.recv_timeout(limit) == Err(RecvTimeoutError::Timeout) {
                late.cancel();
            }
        });
    if timer.is_err() {
        log_key_store_error(name, "no thread for the timer");
        return Err(KeyStoreError::Unavailable);
    }
    let answer = step(&cancellable);
    // The timer ends as its channel closes.
    drop(done);
    answer.map_err(absent(name))
}

impl Bus {
    /// Opens a session on the bus of the user.
    fn open() -> Result<Bus, KeyStoreError> {
        let address = within(START, "find the session bus", |cancellable| {
            gio::dbus_address_get_for_bus_sync(BusType::Session, Some(cancellable))
        })?;
        Bus::connect(&address, START, WAIT_FOR_USER)
    }

    /// Connects to the bus at `address`, which has `start` to let the app in, and opens a
    /// session; the bus starts the keyring when it is installed and not running. Any
    /// failure means no keyring answers here.
    fn connect(address: &str, start: Duration, wait: Duration) -> Result<Bus, KeyStoreError> {
        let connection = within(start, "connect to the session bus", |cancellable| {
            DBusConnection::for_address_sync(
                address,
                DBusConnectionFlags::AUTHENTICATION_CLIENT
                    | DBusConnectionFlags::MESSAGE_BUS_CONNECTION,
                None,
                Some(cancellable),
            )
        })?;
        let call = |name: &str, path: &str, interface: &str, method: &str, arguments: Variant| {
            connection.call_sync(
                Some(name),
                path,
                interface,
                method,
                Some(&arguments),
                None,
                DBusCallFlags::NONE,
                millis(start),
                Cancellable::NONE,
            )
        };
        let session = call(
            BUS_NAME,
            SERVICE_PATH,
            SERVICE,
            "OpenSession",
            ("plain", "".to_variant()).to_variant(),
        )
        .map_err(absent("OpenSession"))?
        .get::<(Variant, ObjectPath)>()
        .ok_or(KeyStoreError::Unavailable)?
        .1;
        let (service,) = call(
            "org.freedesktop.DBus",
            "/org/freedesktop/DBus",
            "org.freedesktop.DBus",
            "GetNameOwner",
            (BUS_NAME,).to_variant(),
        )
        .map_err(absent("GetNameOwner"))?
        .get::<(String,)>()
        .ok_or(KeyStoreError::Unavailable)?;
        Ok(Bus {
            connection,
            service,
            session,
            wait,
        })
    }

    /// Calls the service. It may ask the user before it answers.
    fn call(
        &self,
        path: &str,
        interface: &str,
        method: &'static str,
        arguments: Option<&Variant>,
    ) -> Result<Variant, KeyStoreError> {
        self.connection
            .call_sync(
                Some(&self.service),
                path,
                interface,
                method,
                arguments,
                None,
                DBusCallFlags::NONE,
                millis(WAIT_FOR_USER),
                Cancellable::NONE,
            )
            .map_err(|error| {
                log_key_store_error(method, error_name(&error));
                KeyStoreError::Denied
            })
    }

    /// Shows the question `prompt` of the keyring, if there is one, and waits for its
    /// answer.
    fn answer(&self, prompt: &ObjectPath) -> Result<(), KeyStoreError> {
        if prompt.as_str() == NOTHING {
            return Ok(());
        }
        // The answer is a signal: it comes to the main context of this thread.
        let context = MainContext::new();
        context
            .with_thread_default(|| self.show(&context, prompt))
            .unwrap_or(Err(KeyStoreError::Denied))
    }

    fn show(&self, context: &MainContext, prompt: &ObjectPath) -> Result<(), KeyStoreError> {
        // Whether the user closed the question; `None` when they were too long. Shared
        // with `Arc`: GIO may drop a callback on a thread of its own.
        let over: Arc<OnceLock<Option<bool>>> = Arc::default();
        let heard = Arc::clone(&over);
        // Listened to before the question shows.
        let subscription = self.connection.signal_subscribe(
            Some(&self.service),
            Some(PROMPT),
            Some("Completed"),
            Some(prompt.as_str()),
            None,
            DBusSignalFlags::NONE,
            move |_, _, _, _, _, parameters| {
                let answer = parameters.get::<(bool, Variant)>();
                let _ = heard.set(Some(answer.is_none_or(|(closed, _)| closed)));
            },
        );
        let late = Arc::clone(&over);
        let timer = gio::glib::timeout_source_new(self.wait, None, Priority::DEFAULT, move || {
            let _ = late.set(None);
            ControlFlow::Break
        });
        timer.attach(Some(context));
        // No window to attach the question to: the keyring places it itself.
        let shown = self.call(prompt, PROMPT, "Prompt", Some(&("",).to_variant()));
        if shown.is_ok() {
            while over.get().is_none() {
                context.iteration(true);
            }
        }
        timer.destroy();
        self.connection.signal_unsubscribe(subscription);
        shown?;
        match over.get() {
            Some(Some(false)) => Ok(()),
            Some(Some(true)) => Err(KeyStoreError::Denied),
            Some(None) | None => {
                // Too late: the question goes away.
                let _ = self.call(prompt, PROMPT, "Dismiss", None);
                Err(KeyStoreError::Denied)
            }
        }
    }
}

/// The typed answer of a call.
fn typed<T: gio::glib::variant::FromVariant>(reply: &Variant) -> Result<T, KeyStoreError> {
    reply.get::<T>().ok_or(KeyStoreError::Denied)
}

/// `path` as D-Bus takes it.
fn object(path: &str) -> Result<ObjectPath, KeyStoreError> {
    ObjectPath::try_from(path).map_err(|_| KeyStoreError::Denied)
}

impl SecretService for Bus {
    fn items(&self) -> Result<(Vec<String>, Vec<String>), KeyStoreError> {
        let reply = self.call(
            SERVICE_PATH,
            SERVICE,
            "SearchItems",
            Some(&(attributes(),).to_variant()),
        )?;
        let (unlocked, locked) = typed::<(Vec<ObjectPath>, Vec<ObjectPath>)>(&reply)?;
        let text = |paths: Vec<ObjectPath>| paths.into_iter().map(String::from).collect();
        Ok((text(unlocked), text(locked)))
    }

    fn unlock(&self, path: &str) -> Result<(), KeyStoreError> {
        let arguments = (vec![object(path)?],).to_variant();
        let reply = self.call(SERVICE_PATH, SERVICE, "Unlock", Some(&arguments))?;
        self.answer(&typed::<(Vec<ObjectPath>, ObjectPath)>(&reply)?.1)
    }

    fn default_collection(&self) -> Result<Option<String>, KeyStoreError> {
        let arguments = ("default",).to_variant();
        let reply = self.call(SERVICE_PATH, SERVICE, "ReadAlias", Some(&arguments))?;
        let (path,) = typed::<(ObjectPath,)>(&reply)?;
        Ok((path.as_str() != NOTHING).then(|| String::from(path)))
    }

    fn create_default_collection(&self) -> Result<(), KeyStoreError> {
        let properties = HashMap::from([(
            "org.freedesktop.Secret.Collection.Label",
            "Default keyring".to_variant(),
        )]);
        let arguments = (properties, "default").to_variant();
        let reply = self.call(SERVICE_PATH, SERVICE, "CreateCollection", Some(&arguments))?;
        self.answer(&typed::<(ObjectPath, ObjectPath)>(&reply)?.1)
    }

    fn write(&self, collection: &str, key: &ApiKey) -> Result<(), KeyStoreError> {
        let properties = HashMap::from([
            ("org.freedesktop.Secret.Item.Label", LABEL.to_variant()),
            (
                "org.freedesktop.Secret.Item.Attributes",
                attributes().to_variant(),
            ),
        ]);
        // The session, no parameter for `plain`, the value, its type.
        let secret = (
            self.session.clone(),
            Vec::<u8>::new(),
            key.expose_to_key_store().as_bytes(),
            "text/plain; charset=utf8",
        );
        // `true`: over the item with the same attributes.
        let arguments = (properties, secret, true).to_variant();
        let reply = self.call(collection, COLLECTION, "CreateItem", Some(&arguments))?;
        self.answer(&typed::<(ObjectPath, ObjectPath)>(&reply)?.1)
    }

    fn value(&self, item: &str) -> Result<Vec<u8>, KeyStoreError> {
        let arguments = (self.session.clone(),).to_variant();
        let reply = self.call(item, ITEM, "GetSecret", Some(&arguments))?;
        let (secret,) = typed::<((ObjectPath, Vec<u8>, Vec<u8>, String),)>(&reply)?;
        Ok(secret.2)
    }

    fn delete(&self, item: &str) -> Result<(), KeyStoreError> {
        let reply = self.call(item, ITEM, "Delete", None)?;
        self.answer(&typed::<(ObjectPath,)>(&reply)?.0)
    }
}

#[cfg(test)]
mod tests;
