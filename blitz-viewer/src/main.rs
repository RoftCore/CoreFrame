//! Minimal CoreFrame presentation shell rendered by Blitz with Boa scripting.

use std::any::Any;
use std::rc::Rc;
use std::sync::{Arc, Mutex, mpsc};
use std::time::Duration;

use blitz_dom::{DocumentConfig, FontContext, StyleThreading};
use blitz_html::HtmlProvider;
use blitz_net::Provider;
use blitz_traits::net::{Request, Url};
use blitz_traits::shell::ShellProvider;
use blitz_vibey_script::{DefaultScriptFetcher, FetchError, ScriptDocument, ScriptFetcher};
use dioxus_native::prelude::*;
use dioxus_native::{LogicalSize, SubDocumentAttr, WindowAttributes};
use linebender_resource_handle::Blob;

type StdNetProvider = Provider;

#[derive(Clone)]
struct InitialUrl(Url);

struct LoadedPage {
    document: SubDocumentAttr,
}

struct SyncFetcher {
    net: Arc<StdNetProvider>,
}

impl ScriptFetcher for SyncFetcher {
    fn fetch(&self, url: &Url) -> Result<String, FetchError> {
        if url.scheme() != "http" && url.scheme() != "https" {
            return DefaultScriptFetcher.fetch(url);
        }
        let (tx, rx) = mpsc::channel();
        let tx = Arc::new(Mutex::new(Some(tx)));
        let tx_cb = Arc::clone(&tx);
        self.net.fetch_with_callback(
            Request::get(url.clone()),
            Box::new(move |result| {
                if let Ok(mut slot) = tx_cb.lock() {
                    if let Some(sender) = slot.take() {
                        let _ = sender.send(result);
                    }
                }
            }),
        );
        match rx.recv_timeout(Duration::from_secs(30)) {
            Ok(Ok((_, bytes))) => Ok(String::from_utf8_lossy(&bytes).into_owned()),
            Ok(Err(err)) => Err(FetchError::InvalidData(format!("{url}: {err:?}"))),
            Err(_) => Err(FetchError::InvalidData(format!("{url}: timeout"))),
        }
    }
}

struct PageLoader {
    net: Arc<StdNetProvider>,
    shell: Arc<dyn ShellProvider>,
    font_ctx: FontContext,
}

impl PageLoader {
    fn new(net: Arc<StdNetProvider>, shell: Arc<dyn ShellProvider>) -> Self {
        let mut font_ctx = FontContext::default();
        font_ctx
            .collection
            .register_fonts(Blob::new(Arc::new(blitz_dom::BULLET_FONT) as _), None);
        Self {
            net,
            shell,
            font_ctx,
        }
    }

    async fn load(&self, url: Url) -> LoadedPage {
        let response = self.net.fetch_async(Request::get(url.clone())).await;
        let (html, base_url) = match response {
            Ok((resolved, bytes)) => (String::from_utf8_lossy(&bytes).into_owned(), resolved),
            Err(err) => (
                format!(
                    "<!doctype html><html><body style=\"background:#0d0d1a;color:#e6e6e6;font-family:sans-serif;padding:24px\"><h2>CoreFrame could not load this page</h2><pre>{}</pre></body></html>",
                    err
                ),
                url.to_string(),
            ),
        };
        let config = DocumentConfig {
            base_url: Some(base_url),
            net_provider: Some(Arc::clone(&self.net) as _),
            shell_provider: Some(Arc::clone(&self.shell)),
            html_parser_provider: Some(Arc::new(HtmlProvider)),
            font_ctx: Some(self.font_ctx.clone()),
            style_threading: StyleThreading::Parallel,
            ..Default::default()
        };
        let mut document = ScriptDocument::from_markup(&html, config).with_fetcher(SyncFetcher {
            net: Arc::clone(&self.net),
        });
        document.execute_scripts();
        for error in document.take_js_errors() {
            tracing::error!("blitz-vibey-script: {error}");
        }
        LoadedPage {
            document: SubDocumentAttr::new(document),
        }
    }
}

fn main() {
    tracing_subscriber::fmt()
        .with_env_filter("info,js_console=debug,blitz_dom=warn")
        .init();

    let initial_url = std::env::args()
        .skip(1)
        .find_map(|arg| Url::parse(&arg).ok())
        .unwrap_or_else(|| Url::parse("http://127.0.0.1:8420/").expect("default URL"));
    let initial = InitialUrl(initial_url);
    let contexts: Vec<Box<dyn Fn() -> Box<dyn Any> + Send + Sync>> =
        vec![Box::new(move || Box::new(initial.clone()) as Box<dyn Any>)];

    let window_attributes = WindowAttributes::default()
        .with_title("CoreFrame")
        .with_surface_size(LogicalSize::new(1280.0, 800.0));
    let config = dioxus_native::Config::new().with_window_attributes(window_attributes);
    dioxus_native::launch_cfg(app, contexts, vec![Box::new(config)]);
}

fn app() -> Element {
    let initial = try_consume_context::<InitialUrl>()
        .map(|c| c.0)
        .unwrap_or_else(|| Url::parse("http://127.0.0.1:8420/").expect("default URL"));
    let net = use_context::<Arc<StdNetProvider>>();
    let shell = use_context::<Arc<dyn ShellProvider>>();
    let loader = use_hook(move || Rc::new(PageLoader::new(net, shell)));
    let mut document = use_signal(|| None::<SubDocumentAttr>);
    let loaded = use_resource(move || {
        let loader = Rc::clone(&loader);
        let url = initial.clone();
        async move {
            let page = loader.load(url).await;
            Some(page)
        }
    });
    use_effect(move || {
        if loaded.read().is_some() {
            if let Some(page) = loaded.write_unchecked().take().flatten() {
                document.set(Some(page.document));
            }
        }
    });

    rsx! {
        document::Style {
            "html, body {{ margin:0; padding:0; width:100%; height:100%; background:#0d0d1a; }}
             #cf-root {{ width:100vw; height:100vh; display:flex; overflow:hidden; }}
             web-view {{ width:100%; height:100%; display:block; flex:1 1 0; min-width:0; min-height:0; }}
             .cf-loading {{ color:#d6d6d6; font-family:sans-serif; padding:24px; }}"
        }
        div { id: "cf-root",
            if let Some(doc) = document() {
                web-view { "__webview_document": doc }
            } else {
                div { class: "cf-loading", "CoreFrame" }
            }
        }
    }
}
