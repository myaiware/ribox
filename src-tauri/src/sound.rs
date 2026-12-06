// Mutes everything an account's page plays, the way a browser mutes a tab.
use tauri::Webview;

pub fn set_muted(webview: &Webview, muted: bool) -> tauri::Result<()> {
    webview.with_webview(move |platform| platform::set_muted(platform, muted))
}

#[cfg(target_os = "macos")]
mod platform {
    use objc2::{msg_send, runtime::NSObjectProtocol, sel};
    use objc2_web_kit::WKWebView;
    use tauri::webview::PlatformWebview;

    // _WKMediaAudioMuted in WKWebViewPrivate.h.
    const AUDIO_MUTED: usize = 1;

    pub fn set_muted(platform: PlatformWebview, muted: bool) {
        // with_webview runs on the main thread, where the WKWebView lives.
        let webview = unsafe { &*platform.inner().cast::<WKWebView>() };
        // WebKit has no public page mute; Safari mutes its tabs through this one.
        if !webview.respondsToSelector(sel!(_setPageMuted:)) {
            eprintln!("this WebKit cannot mute a page");
            return;
        }
        // Writing the capture bits back as they are keeps a call's microphone from being unmuted.
        let current: usize = if webview.respondsToSelector(sel!(_mediaMutedState)) {
            unsafe { msg_send![webview, _mediaMutedState] }
        } else {
            0
        };
        let state = if muted {
            current | AUDIO_MUTED
        } else {
            current & !AUDIO_MUTED
        };
        unsafe {
            let _: () = msg_send![webview, _setPageMuted: state];
        }
    }
}

#[cfg(target_os = "windows")]
mod platform {
    use tauri::webview::PlatformWebview;
    use webview2_com::Microsoft::Web::WebView2::Win32::ICoreWebView2_8;
    use windows_core::Interface;

    pub fn set_muted(platform: PlatformWebview, muted: bool) {
        let applied = unsafe {
            platform
                .controller()
                .CoreWebView2()
                .and_then(|webview| webview.cast::<ICoreWebView2_8>())
                .and_then(|webview| webview.SetIsMuted(muted))
        };
        if let Err(e) = applied {
            eprintln!("could not mute the account: {e}");
        }
    }
}

#[cfg(target_os = "linux")]
mod platform {
    use tauri::webview::PlatformWebview;
    use webkit2gtk::WebViewExt;

    pub fn set_muted(platform: PlatformWebview, muted: bool) {
        platform.inner().set_is_muted(muted);
    }
}
