# Build from source

You need [rustup](https://rustup.rs). The first `cargo` command in the checkout
installs the Rust version named in `rust-toolchain.toml`, the one CI uses.

On Linux the build also needs a C compiler, pkg-config and the development packages of
libxkbcommon, Wayland, X11 (xcb), fontconfig, FreeType, Vulkan and OpenSSL; on macOS,
the Xcode Command Line Tools. `tools/setup-dev.sh` installs them on Debian and Ubuntu
(apt), Fedora (dnf), Arch (pacman) and macOS; see
[CONTRIBUTING.md](../CONTRIBUTING.md#setting-up). To install them yourself,
`tools/setup-dev.sh --check` names the packages that are missing, and the script has
the list for each package manager.

**Windows:** MSVC toolchain and Visual Studio Build Tools; `tools\setup-dev.ps1`
installs them. See [docs/windows.md](windows.md).

## Without the browser

The quickest path:

```sh
git clone https://github.com/arakunai/arakun
cd arakun
cargo build --release --no-default-features --features shipped
./target/release/arakun
```

`--no-default-features` leaves out the browser and every other optional part.
`--features shipped` adds back the ones a release has, such as reading questions aloud.

## With the browser (CEF)

See [Building with the browser](browser.md#building-with-the-browser-cef).

## The phone page

The page phones open (the phone remote) is a React app in [`phone/`](../phone), built
with Vite. The app embeds the built copy in `phone/dist`, and the Worker in `cloud/`
serves the same folder, so `phone/dist` is committed and `cargo build` needs no Node.
If you change `phone/`, test and build it with Node 24 or newer, and commit
`phone/dist` with your change:

```sh
cd phone
npm ci
npm test        # the screens
npm run build   # writes phone/dist
```

The encryption, the relay link and the model are in `mobile/src/lib`, shared with the
Expo app; `npm test` in `mobile/` runs their tests and checks the encryption against
the Rust side's vectors. A change there changes `phone/dist` too.

CI fails a pull request whose `phone/dist` is not what `npm run build` writes
(`phone/tools/check-dist.sh`).

## The iOS and Android app

The iOS and Android app is the Expo app in [`mobile/`](../mobile), in React Native.
It needs Node 22.13 or newer. [mobile/README.md](../mobile/README.md) says how to run
it in the browser, on a simulator or on a phone, and how it is released to TestFlight
and Google Play.

## Install for your user (Linux)

## The artifact kit

The script artifacts load (`/_kit/kit.js`: the looks and three.js scenes) is built from
[`artifacts-kit/`](../artifacts-kit) with esbuild. The app embeds the built copy in
`artifacts-kit/dist`, which is committed, so `cargo build` needs no Node. If you change
`artifacts-kit/`, test and build it with Node 24 or newer, and commit `dist` with your
change:

```sh
cd artifacts-kit
npm ci
npm test
npm run build      # npm run check fails when dist is out of date
npm run serve      # the examples at http://127.0.0.1:4173
```

`tools/install.sh` builds an optimized binary and installs it to `~/.local/bin`, with a
`.desktop` entry and icons. It prepares CEF with `tools/install-cef.sh` if it is missing
and `CEF_DIST` points at an unpacked distribution. It builds the `release-local` profile,
which rebuilds in seconds after a change; `--full` builds the slower `release` profile
that releases use.

```sh
tools/install.sh               # --full, --debug, --no-browser, --prefix DIR, --uninstall
```
