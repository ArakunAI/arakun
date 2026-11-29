import ArakunKit
import SwiftUI
import UIKit
import WebKit

/// An artifact page over everything: the one HTML file the computer sent,
/// loading until it comes, or why it did not.
struct ArtifactView: View {
    /// The page as the cover opened it. The model's copy moves on from
    /// loading; this one stays on screen while the cover goes away.
    let opened: AppModel.ShownArtifact
    @Environment(AppModel.self) private var model
    @Environment(\.dismiss) private var dismiss

    var body: some View {
        let shown = model.artifact.flatMap { $0.id == opened.id ? $0 : nil } ?? opened
        NavigationStack {
            Group {
                switch shown.state {
                case .ready(_, let html):
                    ArtifactPageView(id: shown.id, html: html)
                        .ignoresSafeArea(edges: .bottom)
                case .failed(let why):
                    Text(why)
                        .font(.callout)
                        .foregroundStyle(Color.textMuted)
                        .multilineTextAlignment(.center)
                        .padding(.horizontal, 24)
                        .frame(maxWidth: .infinity, maxHeight: .infinity, alignment: .top)
                        .padding(.top, 60)
                case .loading:
                    ProgressView()
                        .tint(Color.textMuted)
                        .frame(maxWidth: .infinity, maxHeight: .infinity, alignment: .top)
                        .padding(.top, 60)
                        .accessibilityLabel("Loading the artifact")
                }
            }
            .background(Color.ground.ignoresSafeArea())
            .navigationTitle(title(shown))
            .navigationBarTitleDisplayMode(.inline)
            .toolbarBackground(Color.ground, for: .navigationBar)
            .toolbar {
                ToolbarItem(placement: .topBarTrailing) {
                    Button("Done") { dismiss() }
                }
            }
        }
    }

    private func title(_ shown: AppModel.ShownArtifact) -> String {
        if case .ready(let title, _) = shown.state { return title }
        return shown.name
    }
}

/// The page in a web view that keeps nothing and can reach nothing of the
/// app: no cookies or storage kept past it, no messages to the app, and
/// links tapped to the web open in the browser. Scripts run: pages need them.
private struct ArtifactPageView: UIViewRepresentable {
    /// Which page this is, so an update loads a new one only when it changed.
    let id: UUID
    let html: String

    func makeCoordinator() -> Coordinator { Coordinator() }

    func makeUIView(context: Context) -> WKWebView {
        let config = WKWebViewConfiguration()
        config.websiteDataStore = .nonPersistent()
        config.defaultWebpagePreferences.allowsContentJavaScript = true
        config.preferences.javaScriptCanOpenWindowsAutomatically = false
        let view = WKWebView(frame: .zero, configuration: config)
        view.navigationDelegate = context.coordinator
        view.uiDelegate = context.coordinator
        // No white flash on a dark ground before the page paints.
        view.isOpaque = false
        view.backgroundColor = UIColor(Color.ground)
        load(view, context: context)
        return view
    }

    func updateUIView(_ view: WKWebView, context: Context) {
        guard context.coordinator.loaded != id else { return }
        load(view, context: context)
    }

    private func load(_ view: WKWebView, context: Context) {
        context.coordinator.loaded = id
        // No base URL: the page is `about:blank`, with no origin to reach.
        view.loadHTMLString(html, baseURL: nil)
    }

    @MainActor
    final class Coordinator: NSObject, WKNavigationDelegate, WKUIDelegate {
        var loaded: UUID?

        func webView(_ webView: WKWebView, decidePolicyFor action: WKNavigationAction) async -> WKNavigationActionPolicy {
            // A link with a target of its own has no frame: it would leave the page.
            let mainFrame = action.targetFrame?.isMainFrame ?? true
            switch ArtifactPage.navigation(to: action.request.url, clicked: action.navigationType == .linkActivated,
                                           mainFrame: mainFrame) {
            case .allow:
                return .allow
            case .block:
                return .cancel
            case .openOutside(let url):
                openOutside(url)
                return .cancel
            }
        }

        /// No new windows: a link the page opens in one goes the same way as any other.
        func webView(_ webView: WKWebView, createWebViewWith configuration: WKWebViewConfiguration,
                     for action: WKNavigationAction, windowFeatures: WKWindowFeatures) -> WKWebView? {
            if case .openOutside(let url) = ArtifactPage.navigation(
                to: action.request.url, clicked: action.navigationType == .linkActivated, mainFrame: true) {
                openOutside(url)
            }
            return nil
        }

        /// Not awaited: the browser opens while the page stays as it was.
        private func openOutside(_ url: URL) {
            UIApplication.shared.open(url)
        }
    }
}
