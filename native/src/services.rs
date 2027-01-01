//! Direct calls into the service crates. The channels are the same ones the web UI uses, so behaviour (encodings,
//! safe save, trust rules) is identical; the native UI just skips the JSON bridge and calls `handle` in-process.
use crate::host::NativeHost;
use serde_json::Value;
use std::future::Future;
use std::sync::Arc;
use tm_core::{Host, Res};

/// ---- tests only: answers some channels itself (services on in-memory key stores and local mock servers), `None`
/// passes the call on to the real service.
#[cfg(any(test, feature = "test-support"))]
pub type Interceptor = Arc<dyn Fn(NativeHost, String, Vec<Value>) -> futures::future::BoxFuture<'static, Option<Res>> + Send + Sync>;

#[derive(Clone)]
pub struct Services {
    rt: Arc<tokio::runtime::Runtime>,
    host: NativeHost,
    /// ---- languages that installed extensions bring (ui::ext_host)
    languages: Arc<std::sync::RwLock<Vec<Arc<crate::udl::Udl>>>>,
    #[cfg(any(test, feature = "test-support"))]
    interceptor: Option<Interceptor>,
}

impl Services {
    pub fn new(host: NativeHost) -> std::io::Result<Self> {
        let rt = tokio::runtime::Builder::new_multi_thread()
            .worker_threads(2)
            // Git and LSP flows build deep async frames; the default 2 MB stacks overflow in debug builds
            .thread_stack_size(8 << 20)
            .thread_name("tm-service")
            .enable_all()
            .build()?;
        Ok(Self {
            rt: Arc::new(rt),
            host,
            languages: Default::default(),
            #[cfg(any(test, feature = "test-support"))]
            interceptor: None,
        })
    }

    #[cfg(any(test, feature = "test-support"))]
    pub fn with_interceptor(mut self, f: Interceptor) -> Self {
        self.interceptor = Some(f);
        self
    }

    /// The service runtime, for starting mock servers in tests.
    #[cfg(any(test, feature = "test-support"))]
    pub fn runtime(&self) -> &tokio::runtime::Runtime {
        &self.rt
    }

    pub fn host(&self) -> &NativeHost {
        &self.host
    }

    pub fn set_languages(&self, list: Vec<Arc<crate::udl::Udl>>) {
        *self.languages.write().unwrap_or_else(|e| e.into_inner()) = list;
    }

    pub fn languages(&self) -> Vec<Arc<crate::udl::Udl>> {
        self.languages.read().unwrap_or_else(|e| e.into_inner()).clone()
    }

    /// Run something that starts tasks on the service runtime.
    pub fn enter<T>(&self, f: impl FnOnce() -> T) -> T {
        let _guard = self.rt.enter();
        f()
    }

    /// Start the background parts of the services (file watcher).
    pub fn start(&self) {
        let _guard = self.rt.enter();
        tm_files::start_watcher(Arc::new(self.host.clone()));
    }

    /// Call a channel on the service runtime; the returned future can be awaited from any executor (GPUI's included).
    pub fn call(&self, channel: &str, args: Vec<Value>) -> impl Future<Output = Res> + Send + 'static {
        let (host, channel) = (self.host.clone(), channel.to_string());
        // ---- a remote tab's path is an address: as a local path, fs:write would create folders named after it
        let remote = channel == "fs:write" && args.first().and_then(Value::as_str).is_some_and(|p| crate::remote::parse_url(p).is_some());
        #[cfg(any(test, feature = "test-support"))]
        let interceptor = self.interceptor.clone();
        let task = self.rt.spawn(async move {
            if remote {
                return Err("this file is on a remote server; save it with File: Save first".into());
            }
            #[cfg(any(test, feature = "test-support"))]
            if let Some(f) = interceptor {
                if let Some(r) = f(host.clone(), channel.clone(), args.clone()).await {
                    return r;
                }
            }
            route(&host, &channel, &args).await.unwrap_or_else(|| Err(format!("Channel not available: {channel}")))
        });
        async move { task.await.unwrap_or_else(|e| Err(format!("Service task failed: {e}"))) }
    }

    /// Blocking variant for start-up code and tests.
    pub fn call_blocking(&self, channel: &str, args: Vec<Value>) -> Res {
        self.rt.block_on(self.call(channel, args))
    }
}

impl Services {
    /// The app is closing: end shells, servers, debuggers and the extension host, which may tidy up first.
    pub fn stop(&self) {
        tm_term::kill_all();
        tm_lsp::kill_all();
        tm_remote::kill_all();
        let tidy = async {
            tm_ext::shutdown().await;
            tm_git::dispose().await;
        };
        // a hanging extension must not keep the program open
        let _ = self.rt.block_on(async { tokio::time::timeout(std::time::Duration::from_secs(5), tidy).await });
        tm_dap::dispose();
    }
}

/// Same order as the Tauri shell's dispatcher, without the shell-only channels (dialogs, menus, window state).
pub async fn route<H: Host + Clone>(host: &H, channel: &str, args: &[Value]) -> Option<Res> {
    if let Some(r) = tm_term::handle(host, channel, args).await {
        return Some(r);
    }
    if let Some(r) = tm_spell::handle(host, channel, args).await {
        return Some(r);
    }
    if let Some(r) = tm_files::handle(host, channel, args).await {
        return Some(r);
    }
    if let Some(r) = tm_trust::handle(host, channel, args).await {
        return Some(r);
    }
    if let Some(r) = tm_git::handle(host, channel, args).await {
        return Some(r);
    }
    if let Some(r) = tm_search::handle(host, channel, args).await {
        return Some(r);
    }
    if let Some(r) = tm_dap::handle(host, channel, args).await {
        return Some(r);
    }
    if let Some(r) = tm_lsp::handle(host, channel, args).await {
        return Some(r);
    }
    if let Some(r) = tm_ext::handle(host, channel, args).await {
        return Some(r);
    }
    if let Some(r) = tm_ai::handle(host, channel, args).await {
        return Some(r);
    }
    tm_remote::handle(host, channel, args).await
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn calls_reach_the_file_service_and_unknown_channels_fail_readably() {
        let dir = tm_core::testing::temp_dir("native-svc");
        let (host, _rx) = NativeHost::with_user_data(dir.join("ud"));
        let s = Services::new(host).unwrap();
        let f = dir.join("a.txt");
        let p = f.to_string_lossy().to_string();
        let w = s.call_blocking("fs:write", vec![json!(p), json!("héllo\n"), json!({"encoding": "utf8", "eol": "CRLF"})]).unwrap();
        assert_eq!(w["ok"], json!(true));
        assert_eq!(std::fs::read(&f).unwrap(), "héllo\r\n".as_bytes());
        let r = s.call_blocking("fs:read", vec![json!(p)]).unwrap();
        assert_eq!((r["text"].as_str(), r["eol"].as_str()), (Some("héllo\r\n"), Some("CRLF")));
        assert_eq!(s.call_blocking("nope:x", vec![]).unwrap_err(), "Channel not available: nope:x");
        let remote = s.call_blocking("fs:write", vec![json!("sftp://me@h/srv/a.txt"), json!("x"), json!({})]);
        assert!(remote.unwrap_err().contains("remote server"), "a remote address is never written as a local file");
        assert!(!std::path::Path::new("sftp:").exists());
        assert!(s.host().user_data().is_dir());
        s.start();
    }
}
