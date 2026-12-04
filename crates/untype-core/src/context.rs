//! Tauri-free application context, state registry, event bus, and runtime shim.
//!
//! Mirrors the small subset of `tauri::AppHandle` / `Manager` / `Emitter`
//! methods that Handy's managers use (`state`, `try_state`, `manage`, `emit`,
//! `path`), allowing Handy's battle-tested Rust modules to run verbatim inside
//! a UI-free library crate.

use once_cell::sync::OnceCell;
use serde::Serialize;
use std::any::{Any, TypeId};
use std::collections::HashMap;
use std::fmt;
use std::ops::Deref;
use std::path::PathBuf;
use std::sync::{Arc, RwLock, RwLockReadGuard};
use tokio::sync::broadcast;

use crate::paths;

#[derive(Debug)]
pub struct ContextError(pub String);

impl fmt::Display for ContextError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

impl std::error::Error for ContextError {}

impl From<std::io::Error> for ContextError {
    fn from(e: std::io::Error) -> Self {
        Self(e.to_string())
    }
}

impl From<serde_json::Error> for ContextError {
    fn from(e: serde_json::Error) -> Self {
        Self(e.to_string())
    }
}

/// Broadcast events emitted by `untype-core` for any UI frontend (`untype-gtk`,
/// `untype-hud` via D-Bus, tray icon, or a future Qt frontend).
#[derive(Clone, Debug)]
pub struct CoreEvent {
    pub name: String,
    pub payload: serde_json::Value,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BaseDirectory {
    Resource,
    AppData,
    AppConfig,
    AppLog,
}

pub mod path {
    pub use super::BaseDirectory;
}

pub struct PathResolver<'a> {
    app: &'a AppContext,
}

impl<'a> PathResolver<'a> {
    pub fn app_data_dir(&self) -> Result<PathBuf, ContextError> {
        paths::app_data_dir(self.app)
    }

    pub fn app_log_dir(&self) -> Result<PathBuf, ContextError> {
        paths::app_log_dir(self.app)
    }

    pub fn app_config_dir(&self) -> Result<PathBuf, ContextError> {
        let dir = self.app.config_dir_override().unwrap_or_else(paths::config_dir);
        let _ = std::fs::create_dir_all(&dir);
        Ok(dir)
    }

    pub fn resolve(
        &self,
        relative: impl AsRef<std::path::Path>,
        base: BaseDirectory,
    ) -> Result<PathBuf, ContextError> {
        let rel = relative.as_ref().to_string_lossy();
        match base {
            BaseDirectory::Resource => paths::resolve_resource(&rel),
            BaseDirectory::AppData => Ok(self.app_data_dir()?.join(relative.as_ref())),
            BaseDirectory::AppConfig => Ok(self.app_config_dir()?.join(relative.as_ref())),
            BaseDirectory::AppLog => Ok(self.app_log_dir()?.join(relative.as_ref())),
        }
    }
}

struct AppContextInner {
    state: RwLock<HashMap<TypeId, Box<dyn Any + Send + Sync>>>,
    events: broadcast::Sender<CoreEvent>,
    config_dir: Option<PathBuf>,
    data_dir: Option<PathBuf>,
}

/// Lightweight, cheaply cloneable application context passed through managers.
#[derive(Clone)]
pub struct AppContext {
    inner: Arc<AppContextInner>,
}

/// Compatibility alias so ported Handy modules need minimal signature changes.
pub type AppHandle = AppContext;

pub struct PackageInfo {
    pub name: &'static str,
    pub version: &'static str,
}

impl AppContext {
    pub fn package_info(&self) -> PackageInfo {
        PackageInfo {
            name: "Untype",
            version: env!("CARGO_PKG_VERSION"),
        }
    }

    pub fn new() -> Self {
        Self::with_dirs(None, None)
    }

    pub fn with_dirs(config_dir: Option<PathBuf>, data_dir: Option<PathBuf>) -> Self {
        let (tx, _) = broadcast::channel(512);
        Self {
            inner: Arc::new(AppContextInner {
                state: RwLock::new(HashMap::new()),
                events: tx,
                config_dir,
                data_dir,
            }),
        }
    }

    pub fn config_dir_override(&self) -> Option<PathBuf> {
        self.inner.config_dir.clone()
    }

    pub fn data_dir_override(&self) -> Option<PathBuf> {
        self.inner.data_dir.clone()
    }

    pub fn subscribe(&self) -> broadcast::Receiver<CoreEvent> {
        self.inner.events.subscribe()
    }

    pub fn path(&self) -> PathResolver<'_> {
        PathResolver { app: self }
    }

    /// On Linux, `enigo` and overlay updates do not require hopping to a
    /// platform-specific UI main thread; run inline.
    pub fn run_on_main_thread<F>(&self, f: F) -> Result<(), ContextError>
    where
        F: FnOnce() + Send + 'static,
    {
        f();
        Ok(())
    }
}

impl Default for AppContext {
    fn default() -> Self {
        Self::new()
    }
}

/// Read guard providing transparent `&T` access matching `tauri::State<'_, T>`.
pub struct State<'a, T: Send + Sync + 'static> {
    guard: RwLockReadGuard<'a, HashMap<TypeId, Box<dyn Any + Send + Sync>>>,
    _marker: std::marker::PhantomData<&'a T>,
}

impl<'a, T: Send + Sync + 'static> State<'a, T> {
    pub fn inner(&self) -> &T {
        self.deref()
    }
}

impl<'a, T: Send + Sync + 'static> Deref for State<'a, T> {
    type Target = T;

    fn deref(&self) -> &Self::Target {
        self.guard
            .get(&TypeId::of::<T>())
            .and_then(|b| b.downcast_ref::<T>())
            .expect("managed state missing from AppContext")
    }
}

pub trait Manager {
    fn manage<T: Send + Sync + 'static>(&self, state: T) -> bool;
    fn state<T: Send + Sync + 'static>(&self) -> State<'_, T>;
    fn try_state<T: Send + Sync + 'static>(&self) -> Option<State<'_, T>>;
    fn path(&self) -> PathResolver<'_>;
}

impl Manager for AppContext {
    fn manage<T: Send + Sync + 'static>(&self, state: T) -> bool {
        let mut map = self
            .inner
            .state
            .write()
            .unwrap_or_else(|e| e.into_inner());
        let id = TypeId::of::<T>();
        if map.contains_key(&id) {
            return false;
        }
        map.insert(id, Box::new(state));
        true
    }

    fn state<T: Send + Sync + 'static>(&self) -> State<'_, T> {
        self.try_state::<T>()
            .unwrap_or_else(|| panic!("state `{}` not managed in AppContext", std::any::type_name::<T>()))
    }

    fn try_state<T: Send + Sync + 'static>(&self) -> Option<State<'_, T>> {
        let guard = self
            .inner
            .state
            .read()
            .unwrap_or_else(|e| e.into_inner());
        if guard.contains_key(&TypeId::of::<T>()) {
            Some(State {
                guard,
                _marker: std::marker::PhantomData,
            })
        } else {
            None
        }
    }

    fn path(&self) -> PathResolver<'_> {
        PathResolver { app: self }
    }
}

pub trait Emitter {
    fn emit<S: Serialize>(&self, event: &str, payload: S) -> Result<(), ContextError>;
    fn emit_to<S: Serialize>(
        &self,
        _target: &str,
        event: &str,
        payload: S,
    ) -> Result<(), ContextError> {
        self.emit(event, payload)
    }
}

impl Emitter for AppContext {
    fn emit<S: Serialize>(&self, event: &str, payload: S) -> Result<(), ContextError> {
        let value = serde_json::to_value(payload)?;
        let _ = self.inner.events.send(CoreEvent {
            name: event.to_string(),
            payload: value,
        });
        Ok(())
    }
}

/// Replacement for `tauri_specta::Event`.
pub trait Event: Serialize + Sized {
    const NAME: &'static str;

    fn emit(&self, app: &AppContext) -> Result<(), ContextError> {
        app.emit(Self::NAME, self)
    }
}

/// Shared Tokio runtime backing `async_runtime::{spawn, spawn_blocking, block_on}`.
pub mod async_runtime {
    use super::OnceCell;
    use std::future::Future;
    use tokio::runtime::{Handle, Runtime};

    static GLOBAL_RT: OnceCell<Runtime> = OnceCell::new();

    fn runtime_handle() -> Handle {
        if let Ok(handle) = Handle::try_current() {
            return handle;
        }
        GLOBAL_RT
            .get_or_init(|| {
                tokio::runtime::Builder::new_multi_thread()
                    .enable_all()
                    .thread_name("untype-rt")
                    .build()
                    .expect("failed to start untype Tokio runtime")
            })
            .handle()
            .clone()
    }

    pub fn spawn<F>(future: F) -> tokio::task::JoinHandle<F::Output>
    where
        F: Future + Send + 'static,
        F::Output: Send + 'static,
    {
        runtime_handle().spawn(future)
    }

    pub fn spawn_blocking<F, R>(func: F) -> tokio::task::JoinHandle<R>
    where
        F: FnOnce() -> R + Send + 'static,
        R: Send + 'static,
    {
        runtime_handle().spawn_blocking(func)
    }

    pub fn block_on<F: Future>(future: F) -> F::Output {
        if let Ok(handle) = Handle::try_current() {
            tokio::task::block_in_place(|| handle.block_on(future))
        } else {
            runtime_handle().block_on(future)
        }
    }
}

pub type Error = ContextError;
