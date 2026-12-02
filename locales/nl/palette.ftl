# English source for the command palette (Ctrl+K). Crowdin translates it into locales/<locale>/.
# Every key starts with its area and has a comment that says where it shows.
# Rows, commands and settings listed in the palette come from other files.


## The search field

# Command palette: the placeholder in the search field.
palette-placeholder = Search, run a command or ask an agent…
# Command palette: the placeholder in the search field once a model or branch chip is in it.
palette-placeholder-ask = Ask an agent…
# Command palette: the placeholder after typing > to list only commands.
palette-scope-commands = Run a command…
# Command palette: the placeholder after typing / to find files.
palette-scope-files = Find a file or symbol…
# Command palette: the placeholder after typing : to list only settings.
palette-scope-settings = Change a setting…
# Command palette: the placeholder after typing @ to find people.
palette-scope-people = Find a person…
# Command palette: the placeholder after typing # to find pull requests.
palette-scope-pulls = Find a pull request…
# Command palette, inside a project: the placeholder. $name is the project's name.
palette-filter-project = filter { $name }…
# Command palette, on a person's page: the placeholder. $login is their GitHub login.
palette-filter-person = filter { $login }'s pull requests…
# Command palette, in a project's branches: the placeholder.
palette-filter-branches = filter branches…
# Command palette: the breadcrumb in the search field when a project's branches are listed.
palette-crumb-branches = Branches
# Command palette: the to-do rows are also found by typing these words. A space-separated list of words people would type in your language.
palette-search-todo-words = todo to-do todos to-dos

## Filter tabs above the list

# Command palette: the filter tab that shows every kind of row.
palette-tab-all = All
# Command palette: the filter tab that shows agent sessions.
palette-tab-sessions = Sessions
# Command palette: the filter tab that shows files and code symbols.
palette-tab-files = Files
# Command palette: the filter tab that shows commands.
palette-tab-commands = Commands
# Command palette: the filter tab that shows what Arakun remembers (Memory).
palette-tab-memory = Memory
# Command palette: the filter tab that shows settings.
palette-tab-settings = Settings
# Command palette: the filter tab that shows people on GitHub.
palette-tab-people = People
# Command palette: the filter tab that shows views, projects and branches.
palette-tab-views = Views

## Section headers in the list

# Command palette, nothing typed: the header over sessions and pull requests waiting on the person.
palette-section-needs-you = Needs you
# Command palette, nothing typed: the header over sessions that are working.
palette-section-running = Running
# Command palette, nothing typed: the header over what the person usually opens at this hour.
palette-section-suggested = Suggested now
# Command palette, nothing typed: the header over what the person opened lately.
palette-section-jump-back = Jump back in
# Command palette, nothing typed and nothing opened yet: the header over a few common commands.
palette-section-quick-actions = Quick actions
# Command palette: the header over the rows to do after a quick answer.
palette-section-next = Next
# Command palette: the header over rows that do now what an automation draft would do later.
palette-section-or-now = Or just now
# Command palette: the header over the file and memories related to an error copied to the clipboard.
palette-section-related = Related
# Command palette: the header over the pinned rows.
palette-section-pinned = Pinned
# Command palette: the header over the tips of what to type, such as "> run a command".
palette-section-type-to = Type to
# Command palette: the header over search results that are agent sessions.
palette-kind-sessions = Sessions
# Command palette: the header over search results that are pull requests.
palette-kind-pulls = Pull requests
# Command palette: the header over search results that are people.
palette-kind-people = People
# Command palette: the header over search results that are CI runs.
palette-kind-runs = Runs
# Command palette: the header over search results that are files.
palette-kind-files = Files
# Command palette: the header over search results that are code symbols (functions, types).
palette-kind-symbols = Symbols
# Command palette: the header over search results that are commands.
palette-kind-commands = Commands
# Command palette: the header over search results that are views (tabs of the app).
palette-kind-views = Views
# Command palette: the header over search results that are settings.
palette-kind-settings = Settings
# Command palette: the header over search results that are projects.
palette-kind-projects = Projects
# Command palette: the header over search results that are git branches.
palette-kind-branches = Branches
# Command palette: the header over search results from Memory.
palette-kind-memory = Memory
# Command palette: the header over search results that are automations.
palette-kind-automations = Automations
# Command palette: the header over the person's to-dos.
palette-kind-todo = To-do
# Command palette, on a person's page: the header over their pull requests.
palette-section-their-pulls = Their pull requests
# Command palette: the accessible name of the list of results.
palette-results = Results

## Rows

# Command palette: the line number next to a file related to a copied error. $line is a number.
palette-related-line = line { $line }
# Command palette: a memory related to a copied error. $title is the memory's title.
palette-related-memory = Arakun remembers: { $title }
# Command palette, under an automation draft: the row that opens the pull request it watches. $number is its number, $title its title.
palette-next-open-pull = Open #{ $number } · { $title }
# Command palette, under an automation draft: the row that hands the sentence to an agent.
palette-next-ask-instead = Ask an agent instead
# Command palette, under a quick answer about a failed run: the row that starts a session to fix it.
palette-next-fix = Fix it in a new session
# Command palette, under a quick answer: the row that starts a session to dig further.
palette-next-deeper = Go deeper in a new session
# Command palette, under a quick answer: the row that opens the file it names. $path is the file, $line a line number.
palette-next-open-file = Open { $path } at line { $line }
# Command palette, under a quick answer: the row that re-runs a failed CI run. $run is the run's name, such as "CI".
palette-next-rerun = Re-run { $run }
# Command palette: how many lines a file has, at the end of its row. $count is the number, $shown the same number with separators.
palette-lines =
    { $count ->
        [one] 1 line
       *[other] { $shown } lines
    }

## Notes in the footer

# Command palette footer: after adding a to-do.
palette-note-todo-added = Added to your to-dos
# Command palette footer: after ticking off a to-do.
palette-note-todo-done = Done
# Command palette footer: after opening a ticked-off to-do again.
palette-note-todo-back = Back on your list
# Command palette footer: after copying something.
palette-note-copied = Copied
# Command palette footer: after copying several selected rows. $count is how many.
palette-note-copied-count = Copied { $count }
# Command palette footer: after copying a quick answer.
palette-note-answer-copied = Answer copied
# Command palette footer: after pinning a row. $title is the row, $keys the shortcut that opens it, such as Ctrl+Alt+3.
palette-note-pinned = Pinned “{ $title }”: { $keys } opens it
# Command palette footer: when pinning a tenth row.
palette-note-pins-full = Nine pins at most: unpin one first
# Command palette footer: after unpinning a row. $title is the row.
palette-note-unpinned = Unpinned “{ $title }”
# Command palette footer: a merge refused because GitHub is read-only in this Arakun. $number is the pull request's number.
palette-note-merge-read-only = Did not merge #{ $number }: GitHub is read-only in this Arakun, so nothing was sent.
# Command palette footer: a merge refused because the pull request's head commit is unknown. $number is its number.
palette-note-merge-not-loaded = Did not merge #{ $number }: its latest commit isn't loaded yet; open it in the GitHub tab.
# Command palette footer: Claude could not read a sentence as an automation. $error says why, in English.
palette-note-not-a-rule = Not read as an automation: { $error }
# Command palette footer: while a task goes to the cloud agent.
palette-note-cloud-sending = Sending to the cloud agent…
# Command palette footer: a cloud task was not sent. $error says why, in English.
palette-note-not-sent = Not sent: { $error }

## Cards at the top of the list

# Command palette: a card for a pull request link on the clipboard. $number is its number.
palette-clip-pull = Open PR #{ $number } from your clipboard
# Command palette: a card for an issue link on the clipboard. $number is its number.
palette-clip-issue = Open issue #{ $number } from your clipboard
# Command palette: a card for a GitHub Actions run link on the clipboard. $id is the run's id.
palette-clip-run = Open run { $id } from your clipboard
# Command palette: a card for a commit link on the clipboard. $sha is the commit's short hash.
palette-clip-commit = Open commit { $sha } from your clipboard
# Command palette: a card for a Rust compiler error on the clipboard.
palette-clip-rust-error = From your clipboard: a Rust error
# Command palette: a card for a Rust panic on the clipboard.
palette-clip-rust-panic = From your clipboard: a Rust panic
# Command palette: a card for a TypeScript error on the clipboard.
palette-clip-typescript-error = From your clipboard: a TypeScript error
# Command palette: a card for a Python error on the clipboard.
palette-clip-python-error = From your clipboard: a Python error
# Command palette: a card for a JavaScript error on the clipboard.
palette-clip-javascript-error = From your clipboard: a JavaScript error
# Command palette: a card for a failed test's output on the clipboard.
palette-clip-failed-test = From your clipboard: a failed test
# Command palette: the card that starts an agent session in a branch. $model is the agent or model, $branch the branch, $query what was typed.
palette-ask-in-branch = Ask { $model } in { $branch }: “{ $query }”
# Command palette: the card that starts an agent session. $model is the agent or model, $query what was typed.
palette-ask-about = Ask { $model } about “{ $query }”
# Command palette: under the ask card, before the name of the failed CI run it sends along.
palette-ask-with-failure = With the last failed run as context ·
# Command palette: under the ask card. $project is the project, $branch the branch.
palette-ask-new-session = New session in { $project } · { $branch }
# Command palette: the card that offers a quick answer to a question. $model is the model's name.
palette-quick-offer = Quick answer from { $model }
# Command palette: under the quick answer card.
palette-quick-offer-sub = Enter to ask Claude. Nothing is sent before.
# Command palette: the header of a quick answer. $model is the model's name.
palette-quick-header = Quick answer · { $model }
# Command palette: the header of a quick answer that read CI runs. $model is the model's name, $runs how many runs.
palette-quick-header-runs =
    Quick answer · { $model } · read { $runs ->
        [one] 1 run
       *[other] { $runs } runs
    }
# Command palette: the header of a quick answer that read memories. $model is the model's name, $memories how many.
palette-quick-header-memories =
    Quick answer · { $model } · read { $memories ->
        [one] 1 memory
       *[other] { $memories } memories
    }
# Command palette: the header of a quick answer that read CI runs and memories. $model is the model's name; $runs and $memories are counts.
palette-quick-header-both =
    Quick answer · { $model } · read { $runs ->
        [one] 1 run
       *[other] { $runs } runs
    } and { $memories ->
        [one] 1 memory
       *[other] { $memories } memories
    }
# Command palette: when the quick answer came back empty.
palette-quick-no-answer = Claude gave no answer.
# Command palette: while the quick answer is on its way.
palette-quick-asking = Asking Claude…
# Command palette: the card that offers to read a sentence as an automation.
palette-automation-offer = Read as an automation
# Command palette: the same card while Claude reads the sentence.
palette-automation-reading = Reading it as an automation…
# Command palette: under the automation offer card.
palette-automation-offer-sub = Enter to have Claude read it. Nothing is sent before.
# Command palette: under the automation card while Claude reads the sentence.
palette-automation-reading-sub = Claude is reading the sentence. Typing or closing stops it.
# Command palette: the title of a reminder draft.
palette-automation-reminder = Set a reminder
# Command palette: the title of an automation draft.
palette-automation-create = Create an automation
# Command palette: under a reminder draft. $time is a clock time. The island is Arakun's floating status bar.
palette-automation-rings = Rings at { $time } on the island. Nothing is set until you confirm.
# Command palette: under an automation draft.
palette-automation-understood = Understood as one rule. Nothing runs until you confirm.
# Command palette: the card that adds a to-do. $text is the to-do.
palette-add-todo = Add to-do: { $text }
# Command palette: under the add to-do card, when the text reads like a reminder with no time. Keep the quoted examples natural for your language.
palette-add-todo-no-time = No time given, so it's kept as a to-do. Add “in 30 min” or “at 5pm” to make it ring.
# Command palette: under the add to-do card.
palette-add-todo-sub = Shows under To-do here; Enter on it ticks it off.
# Command palette: the card that asks before merging. $number is the pull request's number, $title its title.
palette-merge-title = Merge #{ $number }: { $title }?
# Command palette: under the merge card. $commit is a short commit hash, $repo the repository (owner/name).
palette-merge-sub = Squash and merge { $commit } on GitHub ({ $repo }). Enter merges, Esc cancels.
# Command palette: the card of a memory that matches what was typed.
palette-remember = Arakun remembers
# Command palette: the cloud agent card before a task is typed.
palette-cloud-title = Send to the cloud agent
# Command palette: under the cloud agent card before a task is typed. Keep “cloud:” as it is: it is what people type.
palette-cloud-empty = Write the task after “cloud:”.
# Command palette: under the cloud agent card's task. arakun-pilot is a product name.
palette-cloud-for = For the cloud agent (arakun-pilot)
# Command palette, cloud agent card: before the choice of where the work goes.
palette-cloud-goes-to = Goes to
# Command palette, cloud agent card: the choice of the open pull request. $number is its number, $title its title.
palette-cloud-pull = PR #{ $number } · { $title }
# Command palette, cloud agent card: the choice of a new branch.
palette-cloud-new-branch = New branch
# Command palette, cloud agent card: after the new branch's name field. main is a git branch name.
palette-cloud-from-main = from main
# Command palette footer: the cloud agent's branch field is empty.
palette-cloud-branch-empty = Give the branch a name.
# Command palette footer: the cloud agent's branch name is not one git takes.
palette-cloud-branch-bad = That branch name won't work: use letters, numbers, - and /.
# Command palette footer: the cloud agent's branch is main.
palette-cloud-branch-main = The task can't go straight to main.
# Command palette footer: the cloud agent card has no task yet. Keep “cloud:” as it is: it is what people type.
palette-cloud-no-task = Write what the agent should do after “cloud:”.
# Command palette footer and a notice: the cloud agent took a task.
palette-cloud-sent = Sent to the cloud agent. The result comes back as a card in GitHub.
# Command palette footer and a notice: the cloud agent took a task. $id is the task's id.
palette-cloud-sent-id = Sent to the cloud agent ({ $id }). The result comes back as a card in GitHub.
# Command palette: what a screen reader says for a tip of what to type. $lead is what to type, such as ">"; $label says what it does.
palette-type-tip = Type { $lead }: { $label }
# Command palette: when the file list is still loading.
palette-reading-files = Reading the project's files…
# Command palette: when nothing matches what was typed. Ctrl+Enter is a key; keep it as it is.
palette-nothing-matches = Nothing matches. Ctrl+Enter asks an agent instead.

## The actions menu (→)

# Command palette, actions menu: its header. $title is the row the actions are for.
palette-actions-title = Actions · { $title }
# Command palette, actions on a CI run: start an agent session to fix it.
palette-action-fix-with-agent = Fix with agent
# Command palette, actions on a CI run: open it in the Runs tab.
palette-action-open-in-runs = Open in Runs
# Command palette, actions on a CI run: run it again.
palette-action-rerun = Re-run
# Command palette, actions on a CI run: copy its log.
palette-action-copy-log = Copy log
# Command palette, actions on a pull request: open it in the GitHub tab.
palette-action-open-in-github-tab = Open in GitHub tab
# Command palette, actions on a pull request: open it in the browser. github.com is a website.
palette-action-open-on-github = Open on github.com
# Command palette, actions on a pull request: copy its link.
palette-action-copy-link = Copy link
# Command palette, actions on a pull request: start an agent session that reviews it.
palette-action-ask-review = Ask an agent to review
# Command palette, actions on a pull request: merge it, after a confirmation.
palette-action-merge = Merge…
# Command palette, actions on a pull request when GitHub is read-only in this Arakun.
palette-action-merge-read-only = Merge… (read-only)
# Command palette, actions on a code symbol: open its file at its line.
palette-action-open-at-line = Open at line
# Command palette, actions menu: open the row.
palette-action-open = Open
# Command palette, actions on a file: start an agent session about it.
palette-action-ask-about = Ask about it
# Command palette, actions on a file: copy its path.
palette-action-copy-path = Copy path
# Command palette, actions on a session: copy its title.
palette-action-copy-title = Copy title
# Command palette, actions on a memory: open the Memory tab.
palette-action-open-memory = Open Memory
# Command palette, actions on a memory: copy its text.
palette-action-copy = Copy
# Command palette, actions on a memory: start an agent session that uses it.
palette-action-ask-with = Ask with it
# Command palette, actions on a branch: open it in the Branches tab.
palette-action-open-in-branches = Open in Branches
# Command palette, actions on a branch: start an agent session on it.
palette-action-new-session-branch = New session on this branch
# Command palette, actions on a branch: copy its name.
palette-action-copy-name = Copy name
# Command palette, actions on a setting: open it in Settings.
palette-action-open-in-settings = Open in Settings
# Command palette, actions on a setting switch: flip it.
palette-action-toggle = Turn on or off
# Command palette, actions on a card or automation: do it.
palette-action-run = Run
# Command palette, actions menu: pin the row to the top of the palette and the sidebar.
palette-action-pin = Pin
# Command palette, actions menu: unpin the row.
palette-action-unpin = Unpin

## Rows selected with Space

# Command palette: the count in the bar over selected rows. $count is how many.
palette-selected = { $count } selected
# Command palette footer: how many rows are selected. $marked and $total are numbers.
palette-selected-of = { $marked } of { $total } selected
# Command palette, selected sessions: summarize them.
palette-bulk-summarize = Summarize
# Command palette, selected rows: pin them.
palette-bulk-pin = Pin
# Command palette, selected rows: copy them.
palette-bulk-copy = Copy
# Command palette, selected rows: open each one.
palette-bulk-open-all = Open all

## The footer

# Command palette footer, after ↑ ↓: move the selection.
palette-hint-move = move
# Command palette footer, after ↵: open the row.
palette-hint-open = open
# Command palette footer, after →: show the row's actions.
palette-hint-actions = actions
# Command palette footer, after ↵: run the action.
palette-hint-run = run
# Command palette footer, after ←: back out of the actions menu or a page.
palette-hint-back = back
# Command palette footer, after Space: select the row.
palette-hint-select = select
# Command palette footer, after Ctrl+A: select all rows.
palette-hint-all = all
# Command palette footer, after Esc: clear the selection.
palette-hint-clear = clear
# Command palette footer, after Tab: continue the quick answer in a real session.
palette-hint-keep-chatting = keep chatting
# Command palette footer, after Ctrl+C: copy the quick answer.
palette-hint-copy-answer = copy answer
# Command palette footer, after ↵: confirm the draft.
palette-hint-confirm = confirm
# Command palette footer, after Esc: cancel.
palette-hint-cancel = cancel
# Command palette footer, after ↵: send the question to Claude.
palette-hint-ask-claude = ask Claude
# Command palette footer, after ↵: have Claude read the sentence as an automation.
palette-hint-read-automation = read as an automation
# Command palette footer, after Ctrl+↵: start an agent session with what was typed.
palette-hint-ask-agent = ask an agent
# Command palette footer, after ↵: send the cloud task.
palette-hint-send = send
# Command palette footer, after Tab: switch the cloud task between the pull request and a new branch.
palette-hint-pull-or-branch = PR or new branch
# Command palette footer, after ↵: merge the pull request.
palette-hint-merge = merge
# Command palette footer, after →: go into a project or person.
palette-hint-go-in = go in
# Command palette footer, after ⌫: leave the page.
palette-hint-up-level = up one level
# Command palette footer, after ↵: flip the setting.
palette-hint-toggle = toggle
# Command palette footer, after Tab: switch the filter tab.
palette-hint-filter = filter
# Command palette footer, after Alt+P: pin the row.
palette-hint-pin = pin
# Command palette footer: before the quick answer's model and size. $model is the model's name, $tokens a number.
palette-tokens =
    { $model } · { $tokens ->
        [one] 1 token
       *[other] { $tokens } tokens
    }
# Command palette footer, under a draft.
palette-footer-nothing-runs = Nothing runs until you confirm
# Command palette footer, under an offer to ask Claude.
palette-footer-nothing-sent = Nothing is sent until you press Enter
# Command palette footer, under the cloud agent card.
palette-footer-nothing-goes = Nothing goes until you press Enter
# Command palette footer: how many actions the menu has. $count is the number, $shown the same number with separators.
palette-count-actions =
    { $count ->
        [one] 1 action
       *[other] { $shown } actions
    }
# Command palette footer, on a page: how many rows. $count is the number, $shown the same number with separators.
palette-count-items =
    { $count ->
        [one] 1 item
       *[other] { $shown } items
    }
# Command palette footer, settings only: how many. $count is the number, $shown the same number with separators.
palette-count-settings =
    { $count ->
        [one] 1 setting
       *[other] { $shown } settings
    }

## The preview pane on the right

# Command palette preview: when no row is selected.
palette-preview-nothing = Nothing selected
# Command palette preview: a session's state, an agent at work.
palette-status-working = Working
# Command palette preview: a session's state, waiting on the person.
palette-status-needs-you = Needs you
# Command palette preview: a session's state, stopped on an error; also a failed CI run.
palette-status-failed = Failed
# Command palette preview: a session's state, nothing happening.
palette-status-idle = Idle
# Command palette preview of a session: the label under the number of lines added.
palette-stat-lines = lines
# Command palette preview of a session: the label under the number of lines removed.
palette-stat-removed = removed
# Command palette preview of a session: the label under the number of files changed.
palette-stat-files = files
# Command palette preview of a session: the label under what it cost.
palette-stat-cost = cost
# Command palette preview of a pull request: when it was opened. $when is a time ago, such as "3d".
palette-pull-opened = opened { $when }
# Command palette preview of a pull request: the label of its author.
palette-prop-author = Author
# Command palette preview of a pull request: the label of its CI checks.
palette-prop-checks = Checks
# Command palette preview of a pull request: the label of whether it can merge.
palette-prop-merge = Merge
# Command palette preview of a pull request: the label of its lines and files changed.
palette-prop-changes = Changes
# Command palette preview of a pull request: after the lines added and removed. $count is how many files changed.
palette-changes-files =
    · { $count ->
        [one] 1 file
       *[other] { $count } files
    }
# Command palette preview, after →: show the row's actions.
palette-preview-hint-actions = actions
# Command palette preview, after ↵: open the row.
palette-preview-hint-open = open
# Command palette preview of a person: the label under how many pull requests wait on you.
palette-person-for-you = for you
# Command palette preview of a person: the label under how many of your pull requests wait on them.
palette-person-waiting = waiting on them
# Command palette preview of a person: the label under how many pull requests they have open.
palette-person-open = open
# Command palette preview of a person, after →: list their pull requests.
palette-preview-hint-their-pulls = their pull requests
# Command palette preview of a CI run: the label of its commit.
palette-prop-commit = Commit
# Command palette preview of a CI run, after →: what its actions are.
palette-preview-hint-run-actions = fix, re-run, copy log
# Command palette preview of a command: the label of its keyboard shortcut.
palette-prop-shortcut = Shortcut
# Command palette preview of a command: the label of the arakun command line that does the same.
palette-prop-cli = CLI
# Command palette preview: the small label over a command.
palette-eyebrow-command = command
# Command palette preview: the small label over a view (a tab of the app).
palette-eyebrow-view = view
# Command palette preview, after Ctrl+P: pin the row.
palette-preview-hint-pin = pin
# Command palette preview of a setting switch: the label before the key that flips it.
palette-prop-toggle = Toggle
# Command palette preview of a setting switch: the label of whether it is on.
palette-prop-status = Status
# Command palette preview of a setting switch that is on.
palette-setting-on = On
# Command palette preview of a setting switch that is off.
palette-setting-off = Off
# Command palette preview of a setting that is not a switch: the label before the key that opens it.
palette-prop-open-in-settings = Open in Settings
# Command palette preview of a project: the label of its branch.
palette-prop-branch = Branch
# Command palette preview of a project: the label of how many environments it has.
palette-prop-environments = Environments
# Command palette preview of a project: the label of how many sessions it has.
palette-prop-sessions = Sessions
# Command palette preview of a project, after →: go into it.
palette-preview-hint-go-in = go in
# Command palette preview of a branch: the small label over it. $project is the project's name.
palette-eyebrow-branch = { $project } · branch
# Command palette preview of a branch, after ↵: open it in the Branches tab.
palette-preview-hint-open-in-branches = open in Branches
# Command palette preview of a memory: the label of its kind, such as "fact".
palette-prop-kind = Kind
# Command palette preview of a memory: the label of the files it is about.
palette-prop-files = Files
# Command palette preview of a memory: the label of how often it was used.
palette-prop-used = Used
# Command palette preview of a memory: how often it was used. $count is a number.
palette-used-times =
    { $count ->
        [one] 1 time
       *[other] { $count } times
    }
# Command palette preview of a memory: the small label over it. $id is its id, $scope says whose it is, $age how old it is (such as "3d").
palette-eyebrow-memory = memory { $id } · { $scope } · { $age }
# Command palette preview of a memory: its scope, when it belongs to the project.
palette-memory-scope-project = project
# Command palette preview of a memory: its scope, when it belongs to every project.
palette-memory-scope-global = global
# Command palette preview of a file: the small label over it. $path is the file, $count its number of lines, $shown the same number with separators.
palette-eyebrow-file =
    { $path } · { $count ->
        [one] 1 line
       *[other] { $shown } lines
    }
# Command palette preview of a file, while it is read.
palette-preview-reading = Reading…
# Command palette preview of a file that cannot be shown.
palette-preview-no-file = No preview for this file
# Command palette preview of a file, after ↵: open it at the line found.
palette-preview-hint-open-at-line = open at line
# Command palette preview of a file, after →: start an agent session about it.
palette-preview-hint-ask-about = ask about it
# Command palette preview of a GitHub link on the clipboard that is not in the GitHub tab.
palette-preview-clip-unknown = Not in your GitHub queue yet: Enter opens it in the GitHub tab.
# Command palette preview of the ask card. $model is the agent or model.
palette-preview-ask-title = New session with { $model }
# Command palette preview of the ask card.
palette-preview-ask-text = Starts a session with what you typed as the first message. Nothing is sent until you press Enter.
# Command palette preview of a quick answer about a failed CI run: the small label over it. $id is the run's number, $branch its branch.
palette-eyebrow-run = run #{ $id } · { $branch }
# Command palette preview of a quick answer: the small label over it. $model is the model's name.
palette-eyebrow-quick = quick answer · { $model }
# Command palette preview of a quick answer.
palette-preview-quick-text = A short answer from a small model, with what Arakun already knows. Tab keeps chatting in a real session.
# Command palette preview of the quick answer offer: its title.
palette-preview-quick-offer-title = Ask Claude for a short answer
# Command palette preview of the quick answer offer: what is sent where. Anthropic, Claude Code and Claude are names.
palette-preview-quick-offer-text = Enter sends the question, the memories that match it and the failed CI runs of this branch to Anthropic through Claude Code, on your Claude account. Nothing is sent before.
# Command palette preview of the automation offer: the small label over it. $model is the model's name.
palette-eyebrow-automation-model = automation · { $model }
# Command palette preview of the automation offer: its title.
palette-preview-automation-offer-title = Read it as an automation
# Command palette preview of the automation offer: what is sent where. Anthropic and Claude Code are names.
palette-preview-automation-offer-text = Enter sends the sentence and your session titles to Anthropic through Claude Code, which reads it as a rule. You still confirm the rule before it waits. Nothing is sent before.
# Command palette preview of an automation draft: the label of the pull request's checks it watches.
palette-prop-watching = Watching
# Command palette preview of an automation draft: the checks it watches. $total is how many checks, $passed how many passed.
palette-watching-checks =
    { $total ->
        [one] 1 check
       *[other] { $total } checks
    } · { $passed }/{ $total } passed
# Command palette preview of an automation draft: the label of who must approve before it can merge.
palette-prop-needs = Needs
# Command palette preview of an automation draft: the label of how it merges.
palette-prop-merge-method = Merge method
# Command palette preview of an automation draft: the merge method. $method is a git word, such as squash.
palette-merge-method-default = { $method } (repo default)
# Command palette preview of a reminder draft: the label of when it rings.
palette-prop-rings = Rings
# Command palette preview of an automation draft: the label of when it stops waiting.
palette-prop-expires = Expires
# Command palette preview of an automation draft: when it stops waiting. $hours is a number of hours.
palette-expires-in = in { $hours } h
# Command palette preview of a reminder draft: the small label over it.
palette-eyebrow-reminder-draft = reminder · draft
# Command palette preview of an automation draft: the small label over it.
palette-eyebrow-automation-draft = automation · draft
# Command palette preview of an automation draft.
palette-preview-automation-text = It shows in Automations, and you can cancel it there or from here.
# Command palette preview of a to-do draft: the small label over it.
palette-eyebrow-todo-draft = to-do · draft
# Command palette preview of a to-do draft. Keep “to-do” as it is: it is what people type.
palette-preview-todo-text = Kept in your to-dos. Type “to-do” here to see them.
# Command palette preview of a cloud task that goes to the open pull request. $number is its number, $title its title.
palette-preview-cloud-pull = Works on your pull request #{ $number } ({ $title }) and pushes commits there.
# Command palette preview of a cloud task that goes to a new branch. main is a git branch name.
palette-preview-cloud-branch = Opens a new branch from main and leaves a pull request with the work.
# Command palette preview of a cloud task: the small label over it. arakun-pilot is a product name.
palette-eyebrow-cloud = arakun-pilot · task
# Command palette preview of a cloud task.
palette-preview-cloud-text = Runs in the cloud, not on this machine. When it's done, the result comes back as a card in the GitHub tab.
# Command palette preview of the merge card.
palette-preview-merge-text = Merging writes to GitHub. Enter squashes and merges the commit shown here, and says why when GitHub refuses.
# Command palette preview of an error on the clipboard: the small label over it. $count is how many lines it has.
palette-eyebrow-clipboard =
    clipboard · { $count ->
        [one] 1 line
       *[other] { $count } lines
    }
# Command palette preview of an error on the clipboard: what Enter does.
palette-preview-error-hint = Enter starts a session with the error and its file as context
# Command palette › Automation card: the short capital word before the trigger, as in "WHEN checks pass".
palette-card-when = WHEN
# Command palette › Automation card: the short capital word before the first step.
palette-card-do = DO
# Command palette › Automation card: the short capital word before each later step.
palette-card-then = THEN
