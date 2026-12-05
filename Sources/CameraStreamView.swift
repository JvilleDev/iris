import SwiftUI
import WebKit

enum StreamTileStatus {
    case connecting
    case playing
    case failed(String)
}

struct CameraStreamView: NSViewRepresentable {
    let streamName: String
    var onStatusChange: ((StreamTileStatus) -> Void)?
    var objectFit: String = "cover"
    @EnvironmentObject private var log: EventLog

    func makeNSView(context: Context) -> WKWebView {
        let hideControlsScript = """
        const style = document.createElement('style');
        style.innerHTML = `
            * { margin: 0 !important; padding: 0 !important; pointer-events: none !important; user-select: none !important; }
            html, body { background: black !important; width: 100% !important; height: 100% !important; overflow: hidden !important; pointer-events: none !important; }
            video-stream { width: 100% !important; height: 100% !important; display: block !important; pointer-events: none !important; }
            video { width: 100% !important; height: 100% !important; object-fit: \(objectFit) !important; pointer-events: none !important; }
            video::-webkit-media-controls { display: none !important; opacity: 0 !important; -webkit-appearance: none !important; }
            video::-webkit-media-controls-enclosure { display: none !important; }
            video::-webkit-media-controls-panel { display: none !important; }
            .controls, form, input, select, button, div, span, p, label, .mode, .info, .status, .error { display: none !important; visibility: hidden !important; opacity: 0 !important; }
        `;
        (document.head || document.documentElement).appendChild(style);

        const stripControls = () => {
            document.querySelectorAll('video').forEach(v => {
                v.controls = false;
                v.removeAttribute('controls');
                v.muted = true;
            });
            document.querySelectorAll('video-stream').forEach(vs => {
                if (vs.shadowRoot && !vs.shadowRoot.querySelector('#clean-style')) {
                    const st = document.createElement('style');
                    st.id = 'clean-style';
                    st.innerHTML = `
                        div, span, p, label, .mode, .info, .status, .error, .mode-box { display: none !important; opacity: 0 !important; visibility: hidden !important; }
                        video { width: 100% !important; height: 100% !important; object-fit: \(objectFit) !important; }
                    `;
                    vs.shadowRoot.appendChild(st);
                }
            });
        };
        document.addEventListener('DOMContentLoaded', stripControls);
        setInterval(stripControls, 300);
        """

        let userScript = WKUserScript(source: hideControlsScript, injectionTime: .atDocumentStart, forMainFrameOnly: false)
        let controller = WKUserContentController()
        controller.addUserScript(userScript)

        let config = WKWebViewConfiguration()
        config.userContentController = controller
        config.mediaTypesRequiringUserActionForPlayback = []

        let webView = WKWebView(frame: .zero, configuration: config)
        webView.setValue(false, forKey: "drawsBackground") // Fondo transparente en macOS

        let streamURLString = "http://127.0.0.1:1984/stream.html?src=\(streamName)&mode=webrtc,mse,hls"
        if let url = URL(string: streamURLString) {
            webView.load(URLRequest(url: url))
        }

        DispatchQueue.main.asyncAfter(deadline: .now() + 1.5) {
            onStatusChange?(.playing)
        }
        return webView
    }

    func updateNSView(_ nsView: WKWebView, context: Context) {}
}


