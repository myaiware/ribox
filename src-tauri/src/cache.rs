// Clears what the account can download again. Cookies, local storage and IndexedDB keep the sign-in.
use tauri::{Manager, Webview};
use uuid::Uuid;

pub fn clear(webview: &Webview, id: Uuid) -> tauri::Result<()> {
    let app = webview.app_handle().clone();
    webview.with_webview(move |platform| {
        platform::clear(platform, move || {
            let _ = crate::shell::reload(&app, id);
        })
    })
}

#[cfg(target_os = "macos")]
mod platform {
    use block2::RcBlock;
    use objc2_foundation::{NSDate, NSSet};
    use objc2_web_kit::{
        WKWebView, WKWebsiteDataTypeDiskCache, WKWebsiteDataTypeFetchCache,
        WKWebsiteDataTypeMemoryCache, WKWebsiteDataTypeOfflineWebApplicationCache,
    };
    use tauri::webview::PlatformWebview;

    pub fn clear(platform: PlatformWebview, done: impl Fn() + Send + 'static) {
        // with_webview runs on the main thread, where the WKWebView lives.
        let webview = unsafe { &*platform.inner().cast::<WKWebView>() };
        let types = unsafe {
            NSSet::from_slice(&[
                WKWebsiteDataTypeDiskCache,
                WKWebsiteDataTypeMemoryCache,
                WKWebsiteDataTypeFetchCache,
                WKWebsiteDataTypeOfflineWebApplicationCache,
            ])
        };
        let store = unsafe { webview.configuration().websiteDataStore() };
        let done = RcBlock::new(done);
        unsafe {
            store.removeDataOfTypes_modifiedSince_completionHandler(
                &types,
                &NSDate::distantPast(),
                &done,
            );
        }
    }
}

#[cfg(target_os = "windows")]
mod platform {
    use tauri::webview::PlatformWebview;
    use webview2_com::{
        ClearBrowsingDataCompletedHandler,
        Microsoft::Web::WebView2::Win32::{
            ICoreWebView2Profile2, ICoreWebView2_13,
            COREWEBVIEW2_BROWSING_DATA_KINDS_CACHE_STORAGE,
            COREWEBVIEW2_BROWSING_DATA_KINDS_DISK_CACHE,
        },
    };
    use windows_core::Interface;

    pub fn clear(platform: PlatformWebview, done: impl Fn() + Send + 'static) {
        let kinds = COREWEBVIEW2_BROWSING_DATA_KINDS_DISK_CACHE
            | COREWEBVIEW2_BROWSING_DATA_KINDS_CACHE_STORAGE;
        let handler = ClearBrowsingDataCompletedHandler::create(Box::new(move |_| {
            done();
            Ok(())
        }));
        let cleared = unsafe {
            platform
                .controller()
                .CoreWebView2()
                .and_then(|webview| webview.cast::<ICoreWebView2_13>())
                .and_then(|webview| webview.Profile())
                .and_then(|profile| profile.cast::<ICoreWebView2Profile2>())
                .and_then(|profile| profile.ClearBrowsingData(kinds, &handler))
        };
        if let Err(e) = cleared {
            eprintln!("could not clear the cache: {e}");
        }
    }
}

#[cfg(target_os = "linux")]
mod platform {
    use tauri::webview::PlatformWebview;
    use webkit2gtk::{
        gio, glib, WebContextExt, WebViewExt, WebsiteDataManagerExtManual, WebsiteDataTypes,
    };

    pub fn clear(platform: PlatformWebview, done: impl Fn() + Send + 'static) {
        let Some(manager) = platform
            .inner()
            .context()
            .and_then(|context| context.website_data_manager())
        else {
            return;
        };
        let types = WebsiteDataTypes::DISK_CACHE
            | WebsiteDataTypes::MEMORY_CACHE
            | WebsiteDataTypes::OFFLINE_APPLICATION_CACHE
            | WebsiteDataTypes::DOM_CACHE;
        manager.clear(
            types,
            glib::TimeSpan::from_seconds(0),
            None::<&gio::Cancellable>,
            move |_| done(),
        );
    }
}
