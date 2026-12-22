# A cloud machine's image does not follow releases

A Cloudflare snapshot restores only on the image it was taken from. The image of a
cloud machine installed the newest `arakun-server` and was built again on every
release deploy, so each release started every machine from an empty disk: the
clones, the commits not pushed yet and the plan sign-ins were gone. From #2124 on,
the image changes only when we change it on purpose. `arakun-server` and the
agents' CLIs live on the machine's own disk and update there at each start, to the
versions the Worker names.

We first kept no copy of the files in storage we own, for the save and restore path
and the storage it adds. That changed on 2026-12-23 (#3162): each sleep also saves
`/work` and the agents' home to R2, and a start from the image puts them back. It costs
a few seconds of each sleep and the storage. The image still does not follow releases:
the plan sign-ins, the server's sessions and the installed dependencies are not in the
copy.

The cost: the server a machine runs is not the one its image was built with, so
ask the machine which version it runs. An image change, such as a security update
of the base, still resets what the copy leaves out, so owners get a notice before one, and
several image changes go out in one deploy. The disk still depends on Cloudflare's
snapshots, which go 30 days after the last wake (#2128).
