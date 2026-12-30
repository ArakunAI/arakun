# Versions and compatibility

What an Arakun version number means, what keeps working when you update, and how far
apart your computers and phones may be.

This policy starts with 1.0.0. The 0.x releases promise none of it: any of them may
change anything.

## Version numbers

A version is `major.minor.patch`, such as `1.4.2`.

| Release | What it may bring |
| -- | -- |
| Major (`2.0.0`) | Anything, including removing or changing something [covered](#what-is-covered). Its release notes say what, and what to use instead. |
| Minor (`1.5.0`) | New features, and changes to what is not covered. What is covered still works. It may [deprecate](#how-something-goes-away) something. |
| Patch (`1.4.3`) | Fixes only. |

One exception: when the only way to close a security hole is to break something covered,
a minor or patch release may do it. The release notes then say what broke and why.

[Nightly builds](updates-and-verification.md#nightly-builds) and release candidates are
not covered.

## What is covered

Within one major version:

- **Commands.** Every `arakun` command in [Command line](cli.md) keeps its name, its
  arguments, its flags and what they do. An exit code the docs name keeps its meaning.
- **`--json` output.** A field keeps its name, its type and its meaning;
  [JSON output](json-output.md) lists them. New fields may appear, in any order, and a
  field such as a status may get new values, so skip what you don't know.
- **Actions.** Every name and argument in [Actions](actions.md) keeps working, for
  `arakun action run` and in what you pinned. An action that gets a new name still answers
  to the old one.
- **Your data.** Arakun reads the [files](storage-and-env.md#the-data-folder) that any
  release since 1.0.0 wrote, also after a new major. When you go back to an older release
  of the same major, you keep your projects, sessions and settings; what only the newer
  release knows does not show there.
- **`settings.json`.** A setting keeps its name, its place in the file and its values, so
  a copy you keep or edit by hand still works.
- **Computers, servers and phones.** The desktop app, `arakun server` and the phone and
  watch apps work together across versions, as far apart as
  [Different versions together](#different-versions-together) says.
- **Widgets.** A widget that works in one release works in the later ones, also one from
  the Marketplace: the fields of `widget.toml`, the blocks version it names, and what its
  script can call. An older Arakun may refuse a widget that needs something newer.

## What is not covered

- How the interface looks, where things are in it, and the default shortcuts.
- The words: labels, messages, errors, and what a command prints without `--json`. In
  `--json`, the text inside a field meant for people, such as `message` or `about`. Use
  `--json` in a script.
- Anything the app or the docs call experimental, beta, a pilot or early access.
- The files in the data folder other than `settings.json`, as something to read or write
  yourself. Arakun keeps your data, but may move it to another file or shape.
- The messages between the apps and a server, and on the control socket, as something for
  other programs to speak. Use the `arakun` commands.
- [Environment variables](storage-and-env.md#environment-variables).
- What others make: the agents' own command lines, GitHub, Linear, and the plugins, skills
  and MCP servers in the Marketplace.

What is on neither list is not covered. If you build on something that should be,
[open an issue](https://github.com/arakunai/arakun/issues).

## How something goes away

1. A minor release **deprecates** it. The release notes name it, say what to use instead,
   and give the first version that may drop it. Its page in the docs says the same.
2. It keeps working for the rest of that major version.
3. A new major may remove it, at the earliest 3 months after the release that deprecated
   it. Something deprecated less than 3 months before a major stays until the next one.

## Different versions together

The desktop app updates itself, a phone waits for its app store, and a server you
installed with `install-server` updates when you run that script again. So they are often
on different versions.

**Two releases published at most 3 months apart work together**, whichever side is the
newer one, and also when one is the next major. That holds between the desktop app,
`arakun server` and the phone and watch apps, directly or through the relay.

- The dates are those on the [releases page](https://github.com/arakunai/arakun/releases).
  A phone app has the version of the release it was built from, so it counts from that
  release's date, not from the day the store had it.
- What both versions have works. What only the newer one has does not, and Arakun says
  which side to update.
- Further apart, they may still connect, but nobody tests it. Update the older one first
  when something is off.
