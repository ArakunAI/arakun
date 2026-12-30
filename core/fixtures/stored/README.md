# Stored files of earlier releases

A folder per release, with a file of each kind that release keeps in the
[data folder](../../../docs/storage-and-env.md#the-data-folder), written by hand from
its types and filled with values that are not the defaults. The tests load each one, and check that all of it
is understood and is still there after a save (`every_release` in
`core/src/stored.rs`, and its twin in `src/stored.rs`).

Never change a released file. A release that adds a field or a value to a file gets a
folder with that file; the tests find it by its name.
