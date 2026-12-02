# English source for browser tabs. Crowdin translates it into locales/<locale>/.
# Every key starts with its area and has a comment that says where it shows.

# Browser tab: the grey text in the empty address bar.
browser-address-placeholder = Search or enter address
# Browser tab: the name of a tab with no page in it yet.
browser-new-tab = New tab

# Browser tab, new tab page: the small label at the top, after the tab's name and the branch, when no dev server runs.
browser-home-nothing-running = nothing running
# Browser tab, new tab page: the start of the big title "Nothing to look at yet." The word in browser-home-title-accent follows it.
browser-home-title = Nothing to look at
# Browser tab, new tab page: the last word of the big title "Nothing to look at yet.", in the accent color.
browser-home-title-accent = yet
# Browser tab, new tab page: the full stop that ends the big title "Nothing to look at yet."
browser-home-title-end = .
# Browser tab, new tab page: the paragraph under the title when no dev server runs. A command to start one follows it. The raccoon is Arakun's mascot.
browser-home-lede-empty = No servers running in this environment. The raccoon refuses to inspect a blank page, so start something it can look at:
# Browser tab, new tab page: the paragraph under the title when dev servers run. The raccoon is Arakun's mascot.
browser-home-lede = Type an address, open a server running in this environment, or let an agent bring the page it just built. The raccoon checks it either way.
# Browser tab, new tab page: a playful line under the address bar. localhost is the name of this computer on its own network; keep it.
browser-home-tagline = Works on localhost. Works on staging. Works at 3am.
# Browser tab, new tab page: the button beside the address bar that opens the address.
browser-home-open = Open
# Browser tab, new tab page: a hint at the bottom. F12 is the key; DevTools is Chromium's developer tools, keep the name.
browser-home-devtools = F12 · real DevTools

# Browser tab, right-click menu on a link.
browser-menu-open-link = Open link in new tab
# Browser tab, right-click menu on a link: copies the link's address.
browser-menu-copy-link = Copy link address
# Browser tab, right-click menu on an image.
browser-menu-open-image = Open image in new tab
# Browser tab, right-click menu on an image: copies the image's address.
browser-menu-copy-image = Copy image address
# Browser tab, right-click menu in a text field.
browser-menu-cut = Cut
# Browser tab, right-click menu on selected text.
browser-menu-copy = Copy
# Browser tab, right-click menu in a text field.
browser-menu-paste = Paste
# Browser tab, right-click menu in a text field.
browser-menu-select-all = Select all
# Browser tab, right-click menu on the page: goes back one page.
browser-menu-back = Back
# Browser tab, right-click menu on the page: goes forward one page.
browser-menu-forward = Forward
# Browser tab, right-click menu on the page: loads the page again.
browser-menu-reload = Reload
# Browser tab, right-click menu: opens the developer tools on what was clicked.
browser-menu-inspect = Inspect

# Browser tab: the title of a dialog a web page opened (alert, confirm or prompt). $host is the site, such as example.com.
browser-dialog-says = { $host } says
# Browser tab: the title of a dialog a web page opened, when the page has no site name.
browser-dialog-page-says = This page says
# Browser tab, a web page's dialog: the button that dismisses it.
browser-dialog-cancel = Cancel
# Browser tab, a web page's dialog: the button that accepts it.
browser-dialog-ok = OK

# Browser tab: a button, and a screen reader action, that opens the page in the system's web browser.
browser-open-system = Open in your browser
# Browser tab in a build without the browser: a button that opens the settings for links.
browser-link-settings = Link settings
# Browser tab: the title over the page when the page's process crashed.
browser-error-crashed = This page crashed
# Browser tab: the title over the page when the built-in browser could not start.
browser-error-unavailable = The browser is not available
# Browser tab: the title over the page when the page did not load.
browser-error-load = This page could not be loaded
# Browser tab: the button under a page that did not load. It loads the page again.
browser-retry = Try again
# Browser tab: the reason under "The browser is not available" when Chromium made no page. Chromium is a product name.
browser-create-failed = Chromium could not create the page
# Browser tab: the reason under "The browser is not available" when its files are missing. $path is a file on disk, $command a command to paste in a terminal.
browser-no-runtime = This Arakun has no browser runtime at { $path }. Quit Arakun and install it again: { $command }
# Browser tab on Linux: the reason under "The browser is not available" when the system blocks Chromium's sandbox. AppArmor, Ubuntu and Chromium are names; docs/browser.md is a file and "Browser tabs on Ubuntu" a heading in it, both in English.
browser-no-sandbox = This system blocks the sandbox Chromium keeps web pages in, so Arakun does not start it. Ubuntu 23.10 and later block it with AppArmor; "Browser tabs on Ubuntu" in docs/browser.md shows the rule that allows it.
# Browser tab: the reason under "The browser is not available" when Chromium did not start. $profile is a folder on disk. cef.log is a file name.
browser-start-failed = The browser failed to start. Is another Arakun using { $profile }? See cef.log there.

# Browser tab in a build without the browser: the title over an empty tab.
browser-not-built-tabs = This build has no browser tabs
# A page inside another tab (such as an artifact) in a build without the browser: the title over the empty space.
browser-not-built-pages = This build cannot show pages
# Browser tab in a build without the browser, on macOS: how to get one with it. tools/install.sh is a file.
browser-not-built-why-macos = tools/install.sh builds Arakun with them.
# Browser tab in a build without the browser, on Windows: how to get one with it. `browser` is a cargo feature and docs/windows.md a file; keep both.
browser-not-built-why-windows = A build with the `browser` cargo feature has them (see docs/windows.md).
# Browser tab in a build without the browser, on Linux: how to get one with it. `browser` is a cargo feature; keep it.
browser-not-built-why = Build Arakun with the `browser` cargo feature to get them.
# Browser tab in a build without the browser, when links open in Arakun. "Open links in Arakun" is the name of a setting.
browser-not-built-links-here = Turn off Open links in Arakun to send links to your own browser.
# Browser tab in a build without the browser, when links open in the system's web browser.
browser-not-built-links-system = Links you click open in your own browser.
