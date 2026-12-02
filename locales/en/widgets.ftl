# English source for widgets. Crowdin translates it into locales/<locale>/.
# Every key starts with its area and has a comment that says where it shows.
#
# A widget is a small panel someone wrote, installed from the Marketplace. Its
# author writes three files, widget.toml, main.rhai and sample.json, and many
# messages here tell that author what is wrong in them. Keep file names, field
# names (blocks, sizes, every, why, get_one, headers), function names (refresh,
# view, fetch) and what is between backticks as written.

# Marketplace › a widget's row: the Agents column, the same for every widget.
widget-agents = Runs in Arakun, for any agent
# Marketplace › a widget's row: the Cloud column. Cloud is Arakun Cloud; keep the name.
widget-not-in-cloud = Does not run in Cloud
# Marketplace › a widget's row: its state when it works.
widget-cell-ready = Ready
# Marketplace › a widget's row: its state when a new version waits. $version is a number such as 0.4.2.
widget-cell-update = Update { $version }
# Marketplace › a widget's row: its state on a computer that does not have it.
widget-cell-not-installed = Not installed
# Marketplace › a widget's row: its state when the user turned it off.
widget-cell-paused = Paused
# Marketplace › a widget's row, and the error when it is opened: the Marketplace removed the widget. $why is the reason the Marketplace gave, in English.
widget-cell-pulled = Pulled: { $why }
# Marketplace › a widget's row: the line under its name, when its author is verified. $author is a user name.
widget-kind-verified = Widget · by { $author } · Verified
# Marketplace › a widget's row: the line under its name, when its author is not verified. $author is a user name.
widget-kind-not-verified = Widget · by { $author } · Not verified
# Marketplace › a widget's row: who the widget is set up for. $project is a folder name.
widget-set-for = Just you, in { $project }
# Marketplace › a widget's row, and the place picker: the widget shows in the panel beside the sessions.
widget-place-workspace = Workspace panel
# Marketplace › a widget's row, and the place picker: the widget shows as a tab.
widget-place-tab = Its own tab
# Marketplace › a widget's row, and the place picker: the widget shows in the bar at the bottom of the window.
widget-place-bar = Bar

# A widget's panel: shown in place of a part that this version of Arakun cannot draw.
widget-block-newer = This widget needs a newer Arakun
# The question Arakun asks when a widget's button wants to start a session. $prompt is what the session would be told.
widget-ask-start-session = Start a session with: { $prompt }
# The question Arakun asks when a widget's button wants to open a web address. $url is the address.
widget-ask-open = Open { $url }
# A widget's panel, and its row in the Marketplace: it waits for a token. $label is the token's name as the author wrote it, such as "Vercel token".
widget-needs-token = Needs your { $label }

# Marketplace › install a widget › "It can" list. $host is a site such as api.vercel.com, $count how many hours between two requests. h is short for hours.
widget-can-reach-hours = Reach { $host } every { $count } h
# Marketplace › install a widget › "It can" list. $host is a site, $count how many minutes between two requests. min is short for minutes.
widget-can-reach-minutes = Reach { $host } every { $count } min
# Marketplace › install a widget › "It can" list. $host is a site, $count how many seconds between two requests. s is short for seconds.
widget-can-reach-seconds = Reach { $host } every { $count } s
# Marketplace › install a widget › "It can" list. $path is a file in the project.
widget-can-read = Read { $path } in this project
# Marketplace › install a widget › "It can" list. $label is a token's name, such as "Vercel token"; $host is the only site it is sent to.
widget-can-secret = Use your { $label }, only with { $host }
# Marketplace › install a widget › "It can" list: the reason under "Use your token, only with…".
widget-can-secret-why = Arakun adds it to the request. The widget never sees it.
# Marketplace › install a widget › "It can" list. The branch, commit and remote are Git's.
widget-can-git = See the branch, the commit and the remote
# Marketplace › install a widget › "It can" list: the reason under "See the branch, the commit and the remote".
widget-can-git-why = Nothing else from Git
# Marketplace › install a widget › "It can" list.
widget-can-sessions = See the title and state of this project's sessions
# Marketplace › install a widget › "It can" list: the reason under "See the title and state of this project's sessions".
widget-can-sessions-why = Never their messages
# Marketplace › install a widget › "It can" list, and the list of what an update asks for.
widget-can-notices = Show notices
# Marketplace › install a widget › "It can" list: the reason under "Show notices".
widget-can-notices-why = At most one a minute, with its name
# Marketplace › install a widget › "It can" list.
widget-can-start-session = Start a session, after asking you
# Marketplace › install a widget › "It can" list.
widget-can-open-address = Open an address, after asking you

# Marketplace › install a widget › "It can't" list.
widget-cant-commands = Run commands
# Marketplace › install a widget › "It can't" list.
widget-cant-write = Write or delete files
# Marketplace › install a widget › "It can't" list.
widget-cant-messages = Read your sessions' messages
# Marketplace › install a widget › "It can't" list.
widget-cant-secrets = See your tokens or other secrets
# Marketplace › install a widget › "It can't" list.
widget-cant-clipboard = Read the clipboard
# Marketplace › install a widget › "It can't" list.
widget-cant-reach = Reach an address it did not name

# Marketplace › a widget's update: one line of what the new version asks for. $every is a period as its author wrote it, such as 30s, 5m or 1h.
widget-more-refresh = Refresh every { $every }
# Marketplace › a widget's update: one line of what the new version asks for, and a line of the "It can" list. $host is a site.
widget-more-reach = Reach { $host }
# Marketplace › a widget's update: one line of what the new version asks for. $host is a site, $every a period such as 30s, 5m or 1h.
widget-more-reach-every = Reach { $host } every { $every }
# Marketplace › a widget's update: one line of what the new version asks for. $path is a file in the project.
widget-more-read = Read { $path }
# Marketplace › a widget's update: one line of what the new version asks for. $label is a token's name, $host a site.
widget-more-secret = Use your { $label } with { $host }
# Marketplace › a widget's update: one line of what the new version asks for.
widget-more-git = See the branch and commit
# Marketplace › a widget's update: one line of what the new version asks for.
widget-more-sessions = See this project's sessions
# Marketplace › a widget's update: one line of what the new version asks for.
widget-more-start-sessions = Start sessions
# Marketplace › a widget's update: one line of what the new version asks for.
widget-more-open-addresses = Open addresses
# Marketplace › a widget's update: the new version no longer fits where the widget shows, so it has to move.
widget-more-move = { $place ->
    [workspace] Move out of the workspace panel
    [tab] Move out of its own tab
   *[bar] Move out of the bar
}

# A widget's panel, when it stopped: its script did something the user did not allow. $path is a file.
widget-denied-read = It asked to read { $path }, which you did not allow
# A widget's panel, when it stopped. Git is a product name.
widget-denied-git = It asked for Git, which you did not allow
# A widget's panel, when it stopped.
widget-denied-sessions = It asked for your sessions, which you did not allow
# A widget's panel, when it stopped.
widget-denied-notices = It asked to show notices, which you did not allow
# A widget's panel, when it stopped. $host is a site.
widget-denied-reach = It asked to reach { $host }, which you did not allow
# A widget's panel, when it stopped. $label is a token's name; $host is where the script sent it, $allowed the only site the user allowed.
widget-denied-secret-host = It asked to send your { $label } to { $host }; you allowed it only for { $allowed }
# A widget's panel, when it stopped. $name is the name the script used for a token.
widget-denied-token = It asked for a token named { $name }, which you did not allow
# A widget's panel, when it stopped. $function is a function name, such as fetch.
widget-denied-while-drawing = It called { $function } while drawing, which no widget may do
# A widget's panel, when it stopped: one of its buttons starts a session.
widget-denied-start-sessions = It asked to start sessions, which you did not allow
# A widget's panel, when it stopped: one of its buttons opens a web address.
widget-denied-open-addresses = It asked to open addresses, which you did not allow
# A widget's panel, when its script ran too long.
widget-limit-steps = It took too many steps
# A widget's panel, when its script used too much memory. $what is what grew, in English, such as "Length of string".
widget-limit-size = { $what } grew too large
# A widget's panel, when its script's functions called each other without end.
widget-limit-depth = It called itself too deeply

# Marketplace › install a widget: an error in widget.toml.
widget-manifest-name-length = The name must be 1 to 40 characters
# Marketplace › install a widget: an error in widget.toml. About is the widget's one-line description.
widget-manifest-about-length = About must be 120 characters at most
# Marketplace › install a widget: an error in widget.toml. blocks is a field.
widget-manifest-blocks-zero = blocks must be 1 or more
# Marketplace › install a widget: the widget is too new for this Arakun. $needs and $draws are version numbers.
widget-manifest-blocks-newer = It needs blocks version { $needs }; this Arakun draws version { $draws }. It needs a newer Arakun.
# Marketplace › install a widget: an error in widget.toml. sizes is a field.
widget-manifest-sizes-empty = sizes must name at least one size
# Marketplace › install a widget: an error in widget.toml. $size is what the author wrote, $sizes the list of sizes that exist.
widget-manifest-size-unknown = Unknown size `{ $size }`: use { $sizes }
# Marketplace › install a widget: an error in widget.toml. $size is a size's name.
widget-manifest-size-twice = The size `{ $size }` is listed twice
# Marketplace › install a widget: an error in widget.toml. $host is a site.
widget-manifest-host-twice = The host { $host } is listed twice
# Marketplace › install a widget: an error in widget.toml. $path is a file.
widget-manifest-file-twice = The file { $path } is listed twice
# Marketplace › install a widget: an error in widget.toml. $name is a secret's name.
widget-manifest-secret-label = The secret { $name } needs a label
# Marketplace › install a widget: an error in widget.toml. $name is a secret's name, $host a site. Keep [[needs.net]] as written.
widget-manifest-secret-host = The secret { $name } is for { $host }, which is not in [[needs.net]]
# Marketplace › install a widget: an error in widget.toml. $name is a secret's name; format is a field. Keep the two braces.
widget-manifest-secret-format = The secret { $name }'s format needs one {"{}"}
# Marketplace › install a widget: an error in widget.toml. $name is a secret's name; get_one is a field.
widget-manifest-secret-get-one = The secret { $name }'s get_one must be https
# Marketplace › install a widget: an error in widget.toml. $name is a secret's name.
widget-manifest-secret-twice = The secret { $name } is listed twice
# Marketplace › install a widget: an error in widget.toml. $action is what the author wrote, $actions the list of actions that exist.
widget-manifest-action-unknown = Unknown action `{ $action }`: use { $actions }
# Marketplace › install a widget: an error in widget.toml. $action is an action's name.
widget-manifest-action-twice = The action { $action } is listed twice
# Marketplace › install a widget: an error in widget.toml. $every is what the author wrote for how often it refreshes.
widget-manifest-every-bad = `{ $every }` is not a period: write 30s, 5m or 1h
# Marketplace › install a widget: an error in widget.toml. every is a field; $every is its value and $shortest the least allowed, such as 30s.
widget-manifest-every-short = every is { $every }; the shortest is { $shortest }
# Marketplace › install a widget: an error in widget.toml. every is a field; $every is its value.
widget-manifest-every-long = every is { $every }; the longest is 24h
# Marketplace › install a widget: an error in widget.toml. why is a field with the reason for a need; $of is the host, file or action that lacks one.
widget-manifest-why-missing = { $of } needs a why
# Marketplace › install a widget: an error in widget.toml. why is a field; $of is the host, file or action it belongs to.
widget-manifest-why-long = The why for { $of } is longer than 120 characters
# Marketplace › install a widget: an error in widget.toml. $name is the name the author wrote; $what says which name it is.
widget-manifest-name-chars = { $what ->
    [secret] A secret's name `{ $name }` must be lower case letters, digits and -
    [author] The author `{ $name }` must be lower case letters, digits and -
   *[name] The name in the id `{ $name }` must be lower case letters, digits and -
}
# Marketplace › install a widget: an error in widget.toml. $id is what the author wrote. Keep author/name as written: it is the form.
widget-manifest-id = The id `{ $id }` must be author/name
# Marketplace › install a widget: an error in widget.toml. $version is what the author wrote. semver is the name of a way to number versions.
widget-manifest-version = The version `{ $version }` is not semver, like 0.4.1
# Marketplace › install a widget: an error in widget.toml. $host is what the author wrote, a number address such as 10.0.0.1.
widget-manifest-host-address = The host `{ $host }` is an address; name a host
# Marketplace › install a widget: an error in widget.toml. $host is what the author wrote, with a * in it.
widget-manifest-host-wildcard = The host `{ $host }` has a wildcard; name each host
# Marketplace › install a widget: an error in widget.toml. $host is what the author wrote.
widget-manifest-host-case = The host `{ $host }` must be lower case
# Marketplace › install a widget: an error in widget.toml. $host is what the author wrote.
widget-manifest-host-name = The host `{ $host }` is not a host name
# Marketplace › install a widget, and a widget's panel when a request fails: $host is a name that only works on this computer or network.
widget-manifest-host-private = The host `{ $host }` is not on the public internet
# Marketplace › install a widget: an error in widget.toml. $path is what the author wrote. vercel.json is an example file name.
widget-manifest-file-inside-like = The file `{ $path }` must be a path inside the project, like vercel.json
# Marketplace › install a widget: an error in widget.toml. $path is what the author wrote. Keep . and .. as written.
widget-manifest-file-parts = The file `{ $path }` must not have empty parts, . or ..
# Marketplace › install a widget: an error in widget.toml. $path is what the author wrote.
widget-manifest-file-inside = The file `{ $path }` must be a path inside the project
# Marketplace › install a widget: an error in widget.toml. $path is a file that holds passwords or keys.
widget-manifest-file-secret = The file `{ $path }` is a secret file, which no widget may read
# Marketplace › install a widget: an error in widget.toml. $header is the name of an HTTP header.
widget-manifest-header = A token can't go in the header `{ $header }`

# Marketplace › install a widget: one of its files is not there. $name is a file name.
widget-file-missing = { $name } is missing
# Marketplace › install a widget: it has a file it may not have. $name is a file name; $required and $optional are lists of file names.
widget-file-not-allowed = { $name } is not allowed: a widget has only { $required } and { $optional }
# Marketplace › install a widget from a folder: it has a file it may not have. $name is a file name.
widget-file-not-in-widget = { $name } is not allowed in a widget
# Marketplace › install a widget from a folder: $name is a folder or a link, not a file.
widget-file-not-plain = { $name } is not a plain file
# Marketplace › install a widget: one of its files is not text. $name is a file name. UTF-8 is the name of a text format.
widget-file-not-utf8 = { $name } is not UTF-8
# Marketplace › install a widget from a folder: one file is too big. $name is a file name.
widget-file-large = { $name } is larger than 512 KB
# Marketplace › install a widget: its files are too big together. $size is their size in KB.
widget-files-size = The files take { $size } KB; a widget may take 512 KB
# Marketplace › install a widget: its files are too big together.
widget-files-large = The files take more than 512 KB

# Marketplace › a widget's actions: the widget is not on this computer. $id is its id, such as mrvn/deploy-board.
widget-store-not-installed = { $id } is not installed
# Marketplace › install a widget: it is already there. $name is the widget's name.
widget-store-installed = { $name } is already installed
# Marketplace › install or move a widget: it has no layout for that place. $name is the widget's name.
widget-store-cant-show = { $place ->
    [workspace] { $name } can't show in the workspace panel
    [tab] { $name } can't show in its own tab
   *[bar] { $name } can't show in the bar
}
# Marketplace › update a widget: the same version now has other files, which is not allowed. $name is the widget's name, $version a number such as 0.4.1.
widget-store-changed = { $name } { $version } changed after it was published
# Marketplace › update a widget: there is nothing to allow. $name is the widget's name.
widget-store-no-update = { $name } has no update waiting
# Marketplace › a widget's actions: someone changed its files after it was installed.
widget-store-files-changed = Its files changed on disk since it was installed
# Marketplace › install a widget: the files that came are not the ones the Marketplace's index lists.
widget-store-not-pinned = The files are not the ones the index pinned
# Marketplace › install a widget: its sample does not draw. $size is a size's name, such as wide; $error is what went wrong.
widget-store-preview = Its preview fails at { $size }: { $error }
# Marketplace › install a widget: $repo is not a repository on GitHub.
widget-store-not-repo = { $repo } is not a GitHub repository
# Marketplace › install a widget: $commit is not the 40 characters of a Git commit.
widget-store-not-commit = { $commit } is not a full commit
# Marketplace › install a widget: GitHub did not give a file. $name is a file name, $status an HTTP status such as 403.
widget-store-github = { $name }: GitHub answered { $status }

# Marketplace › install a widget: an error in main.rhai. $name is a function's name and $count how many parameters it must take.
widget-script-no-function = { $count ->
    [one] main.rhai has no { $name }() with { $count } parameter
   *[other] main.rhai has no { $name }() with { $count } parameters
}
# Marketplace › install a widget: an error in sample.json. An object is JSON's { } form.
widget-sample-not-object = sample.json must be an object
# Marketplace › a widget's preview: its script asked for the network, which a preview does not have.
widget-preview-no-network = A preview has no network
# Marketplace › a widget's preview: its script asked for a file, which a preview does not have.
widget-preview-no-files = A preview has no files
# A widget's panel: an error in its script. Blocks are the parts a widget draws; $count is how deep they may nest.
widget-blocks-deep = Blocks nest more than { $count } deep
# A widget's panel: an error in its script. view is a function; $kind is the script language's name for what it returned.
widget-view-not-blocks = view returned { $kind }, not blocks
# A widget's panel: an error in its script. A map is the script language's name for a set of named values.
widget-list-row = A list row must be a map
# A widget's panel: an error in its script. $action is what a button was told to do.
widget-button-action = A button can't `{ $action }`
# A widget's panel: an error in its script. $tone is what the script wrote; the names after "use" are the tones that exist, keep them as written.
widget-tone = `{ $tone }` is not a tone: use success, error, attention, link, muted or category1 to 8
# A widget's panel: an error in its script. $url is the address the script gave.
widget-not-https = `{ $url }` is not an https address
# A widget's panel: an error in its script. fetch is a function; $method is an HTTP method.
widget-fetch-method = fetch can't use { $method }: use GET, POST or HEAD
# A widget's panel: an error in its script. headers is a field; a map is a set of named values.
widget-fetch-headers = headers must be a map
# A widget's panel: an error in its script. fetch is a function; $header is the name of an HTTP header.
widget-fetch-header = fetch can't set the header { $header }
# A widget's panel: its script asked a site too often. $host is the site, $count how many requests it made and $seconds the length of the period in seconds.
widget-fetch-too-often = { $host } was reached { $count } times in its { $seconds } s; wait for the next refresh
# A widget's panel: an error in its script. fetch is a function; $url is the address the script gave.
widget-fetch-https = fetch takes https addresses only, not { $url }
# A widget's panel: an error in its script: an address like https://user@example.com.
widget-fetch-user = An address with a user name is not allowed
# A widget's panel: an error in its script. fetch is a function.
widget-fetch-port = fetch can't use another port
# A widget's panel: an error in its script.
widget-fetch-spaces = An address can't have spaces
# A widget's panel: a request was refused. $host is the site and $address the number address it leads to.
widget-fetch-private = { $host } points at { $address }, which is not on the public internet
# A widget's panel: a request failed. $host is the site.
widget-fetch-redirect-nowhere = { $host } redirected nowhere
# A widget's panel: a request failed. $host is the site.
widget-fetch-redirect-host = { $host } redirected to another host
# A widget's panel: a request failed. $host is the site.
widget-fetch-redirect-many = { $host } redirected too many times
# A widget's panel: an error in its script. refresh is a function; $kind is the script language's name for what it returned.
widget-refresh-not-map = refresh returned { $kind }, not a map
# A widget's panel: an error in its script. The state is what the script keeps between refreshes.
widget-state-deep = The state nests too deep
# A widget's panel: an error in its script. $kind is the script language's name for a value that cannot be kept.
widget-state-not-data = { $kind } is not data
# A widget's panel: it could not read a file. $error is the system's message.
widget-read-project = The project: { $error }
# A widget's panel: it could not read a file. $path is the file.
widget-read-missing = { $path } is not there
# A widget's panel: it could not read a file. $path is the file, which is a link to somewhere else.
widget-read-outside = { $path } leads out of the project
# A widget's panel: it could not read a file. $path is the file, which is a link to a file with passwords or keys.
widget-read-secret = { $path } leads to a secret file
# A widget's panel: it could not read a file. $path is a folder or something else.
widget-read-not-file = { $path } is not a file
# A widget's panel: it could not read a file. $path is the file.
widget-read-large = { $path } is larger than 256 KB
# A widget's panel: it could not read a file. $path is the file.
widget-read-not-text = { $path } is not text
