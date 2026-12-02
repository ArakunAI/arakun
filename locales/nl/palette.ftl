# English source for the command palette (Ctrl+K). Crowdin translates it into locales/<locale>/.
# Every key starts with its area and has a comment that says where it shows.
# Rows, commands and settings listed in the palette come from other files.


## The search field

# Command palette: the placeholder in the search field.
palette-placeholder = Zoeken, voer een commando uit of vraag een agent…
# Command palette: the placeholder in the search field once a model or branch chip is in it.
palette-placeholder-ask = Vraag een agent…
# Command palette: the placeholder after typing > to list only commands.
palette-scope-commands = Voer een opdracht uit…
# Command palette: the placeholder after typing / to find files.
palette-scope-files = Zoek een bestand of symbool…
# Command palette: the placeholder after typing : to list only settings.
palette-scope-settings = Wijzig een instelling…
# Command palette: the placeholder after typing @ to find people.
palette-scope-people = Zoek een persoon…
# Command palette: the placeholder after typing # to find pull requests.
palette-scope-pulls = Zoek een pull request…
# Command palette, inside a project: the placeholder. $name is the project's name.
palette-filter-project = filter { $name }…
# Command palette, on a person's page: the placeholder. $login is their GitHub login.
palette-filter-person = filter { $login }'s pull requests…
# Command palette, in a project's branches: the placeholder.
palette-filter-branches = branches filteren…
# Command palette: the breadcrumb in the search field when a project's branches are listed.
palette-crumb-branches = Filialen
# Command palette: the to-do rows are also found by typing these words. A space-separated list of words people would type in your language.
palette-search-todo-words = todo to-do todos to-dos

## Filter tabs above the list

# Command palette: the filter tab that shows every kind of row.
palette-tab-all = Allemaal
# Command palette: the filter tab that shows agent sessions.
palette-tab-sessions = Sessies
# Command palette: the filter tab that shows files and code symbols.
palette-tab-files = Bestanden
# Command palette: the filter tab that shows commands.
palette-tab-commands = Opdrachten
# Command palette: the filter tab that shows what Arakun remembers (Memory).
palette-tab-memory = Geheugen
# Command palette: the filter tab that shows settings.
palette-tab-settings = Instellingen
# Command palette: the filter tab that shows people on GitHub.
palette-tab-people = Mensen
# Command palette: the filter tab that shows views, projects and branches.
palette-tab-views = Weergaven

## Section headers in the list

# Command palette, nothing typed: the header over sessions and pull requests waiting on the person.
palette-section-needs-you = Heeft je nodig
# Command palette, nothing typed: the header over sessions that are working.
palette-section-running = Lopend
# Command palette, nothing typed: the header over what the person usually opens at this hour.
palette-section-suggested = Voorgesteld nu
# Command palette, nothing typed: the header over what the person opened lately.
palette-section-jump-back = Spring terug in
# Command palette, nothing typed and nothing opened yet: the header over a few common commands.
palette-section-quick-actions = Snelle acties
# Command palette: the header over the rows to do after a quick answer.
palette-section-next = Volgende
# Command palette: the header over rows that do now what an automation draft would do later.
palette-section-or-now = Of net nu
# Command palette: the header over the file and memories related to an error copied to the clipboard.
palette-section-related = Verwante
# Command palette: the header over the pinned rows.
palette-section-pinned = Vastgezet
# Command palette: the header over the tips of what to type, such as "> run a command".
palette-section-type-to = Type naar
# Command palette: the header over search results that are agent sessions.
palette-kind-sessions = Sessies
# Command palette: the header over search results that are pull requests.
palette-kind-pulls = Pull requests
# Command palette: the header over search results that are people.
palette-kind-people = Mensen
# Command palette: the header over search results that are CI runs.
palette-kind-runs = Uitvoeren
# Command palette: the header over search results that are files.
palette-kind-files = Bestanden
# Command palette: the header over search results that are code symbols (functions, types).
palette-kind-symbols = Symbolen
# Command palette: the header over search results that are commands.
palette-kind-commands = Opdrachten
# Command palette: the header over search results that are views (tabs of the app).
palette-kind-views = Weergaven
# Command palette: the header over search results that are settings.
palette-kind-settings = Instellingen
# Command palette: the header over search results that are projects.
palette-kind-projects = Projecten
# Command palette: the header over search results that are git branches.
palette-kind-branches = Filialen
# Command palette: the header over search results from Memory.
palette-kind-memory = Geheugen
# Command palette: the header over search results that are automations.
palette-kind-automations = Automatisering
# Command palette: the header over the person's to-dos.
palette-kind-todo = Taak
# Command palette, on a person's page: the header over their pull requests.
palette-section-their-pulls = Hun pull-aanvragen
# Command palette: the accessible name of the list of results.
palette-results = Resultaten

## Rows

# Command palette: the line number next to a file related to a copied error. $line is a number.
palette-related-line = lijn { $line}
# Command palette: a memory related to a copied error. $title is the memory's title.
palette-related-memory = Arafat herinnert: { $title}
# Command palette, under an automation draft: the row that opens the pull request it watches. $number is its number, $title its title.
palette-next-open-pull = Open #{ $number } · { $title}
# Command palette, under an automation draft: the row that hands the sentence to an agent.
palette-next-ask-instead = Vraag een agent in plaats daarvan
# Command palette, under a quick answer about a failed run: the row that starts a session to fix it.
palette-next-fix = Repareer het in een nieuwe sessie
# Command palette, under a quick answer: the row that starts a session to dig further.
palette-next-deeper = dieper gaan in een nieuwe sessie
# Command palette, under a quick answer: the row that opens the file it names. $path is the file, $line a line number.
palette-next-open-file = Open { $path } op regel { $line}
# Command palette, under a quick answer: the row that re-runs a failed CI run. $run is the run's name, such as "CI".
palette-next-rerun = { $run } opnieuw uitvoeren
# Command palette: how many lines a file has, at the end of its row. $count is the number, $shown the same number with separators.
palette-lines =
    { $count ->
        [one] 1 regel
       *[other] { $shown } regels
    }

## Notes in the footer

# Command palette footer: after adding a to-do.
palette-note-todo-added = Toegevoegd aan uw todos
# Command palette footer: after ticking off a to-do.
palette-note-todo-done = Voltooid
# Command palette footer: after opening a ticked-off to-do again.
palette-note-todo-back = Terug naar je lijst
# Command palette footer: after copying something.
palette-note-copied = Gekoppeld
# Command palette footer: after copying several selected rows. $count is how many.
palette-note-copied-count = { $count } gekopieerd
# Command palette footer: after copying a quick answer.
palette-note-answer-copied = Antwoord gekopieerd
# Command palette footer: after pinning a row. $title is the row, $keys the shortcut that opens it, such as Ctrl+Alt+3.
palette-note-pinned = Vastgepind "{ $title }": { $keys } opent het
# Command palette footer: when pinning a tenth row.
palette-note-pins-full = Minstens negen pinnen: eerst één losmaken
# Command palette footer: after unpinning a row. $title is the row.
palette-note-unpinned = "{ $title }" losgemaakt
# Command palette footer: a merge refused because GitHub is read-only in this Arakun. $number is the pull request's number.
palette-note-merge-read-only = Kon #{ $number } niet samenvoegen: GitHub is alleen-lezen in deze Arakun, dus er is niets verzonden.
# Command palette footer: a merge refused because the pull request's head commit is unknown. $number is its number.
palette-note-merge-not-loaded = Kan #{ $number } niet samenvoegen: de laatste commit is nog niet geladen; open het in het GitHub tabblad.
# Command palette footer: Claude could not read a sentence as an automation. $error says why, in English.
palette-note-not-a-rule = Niet gelezen als een automatisering: { $error}
# Command palette footer: while a task goes to the cloud agent.
palette-note-cloud-sending = Verzenden naar de cloud agent…
# Command palette footer: a cloud task was not sent. $error says why, in English.
palette-note-not-sent = Niet verzonden: { $error}

## Cards at the top of the list

# Command palette: a card for a pull request link on the clipboard. $number is its number.
palette-clip-pull = Open PR #{ $number } van je klembord
# Command palette: a card for an issue link on the clipboard. $number is its number.
palette-clip-issue = Open probleem #{ $number } uit je klembord
# Command palette: a card for a GitHub Actions run link on the clipboard. $id is the run's id.
palette-clip-run = Open run { $id } vanuit je klembord
# Command palette: a card for a commit link on the clipboard. $sha is the commit's short hash.
palette-clip-commit = Open commit { $sha } van je klembord
# Command palette: a card for a Rust compiler error on the clipboard.
palette-clip-rust-error = Van uw klembord: een Rust fout
# Command palette: a card for a Rust panic on the clipboard.
palette-clip-rust-panic = Van uw klembord: een Rust paniek
# Command palette: a card for a TypeScript error on the clipboard.
palette-clip-typescript-error = Van uw klembord: een TypeScript fout
# Command palette: a card for a Python error on the clipboard.
palette-clip-python-error = Van je klembord: een Python fout
# Command palette: a card for a JavaScript error on the clipboard.
palette-clip-javascript-error = Van uw klembord: een JavaScript-fout
# Command palette: a card for a failed test's output on the clipboard.
palette-clip-failed-test = Van uw klembord: een mislukte test
# Command palette: the card that starts an agent session in a branch. $model is the agent or model, $branch the branch, $query what was typed.
palette-ask-in-branch = Vraag { $model } in { $branch }: "{ $query}"
# Command palette: the card that starts an agent session. $model is the agent or model, $query what was typed.
palette-ask-about = Vraag { $model } over "{ $query}"
# Command palette: under the ask card, before the name of the failed CI run it sends along.
palette-ask-with-failure = Met de laatste mislukte uitvoering als context ·
# Command palette: under the ask card. $project is the project, $branch the branch.
palette-ask-new-session = Nieuwe sessie in { $project } · { $branch}
# Command palette: the card that offers a quick answer to a question. $model is the model's name.
palette-quick-offer = Snel antwoord van { $model}
# Command palette: under the quick answer card.
palette-quick-offer-sub = Voer in om Claude te vragen. Er wordt eerder niets verzonden.
# Command palette: the header of a quick answer. $model is the model's name.
palette-quick-header = Snel antwoord · { $model}
# Command palette: the header of a quick answer that read CI runs. $model is the model's name, $runs how many runs.
palette-quick-header-runs =
    Snel antwoord · { $model } · lees { $runs ->
        [one] 1 run
       *[other] { $runs } draait
    }
# Command palette: the header of a quick answer that read memories. $model is the model's name, $memories how many.
palette-quick-header-memories =
    Snel antwoord · { $model } · lees { $memories ->
        [one] 1 geheugen
       *[other] { $memories } memories
    }
# Command palette: the header of a quick answer that read CI runs and memories. $model is the model's name; $runs and $memories are counts.
palette-quick-header-both =
    Snel antwoord · { $model } · lees { $runs ->
        [one] 1 run
       *[other] { $runs } draait
    } en { $memories ->
        [one] 1 geheugen
       *[other] { $memories } memories
    }
# Command palette: when the quick answer came back empty.
palette-quick-no-answer = Claude gaf geen antwoord.
# Command palette: while the quick answer is on its way.
palette-quick-asking = Claude… vragen
# Command palette: the card that offers to read a sentence as an automation.
palette-automation-offer = Lees als een automatisering
# Command palette: the same card while Claude reads the sentence.
palette-automation-reading = Wordt gelezen als automatisering…
# Command palette: under the automation offer card.
palette-automation-offer-sub = Geef aan om Claude het te laten lezen. Niets wordt eerder verzonden.
# Command palette: under the automation card while Claude reads the sentence.
palette-automation-reading-sub = Claude leest de zin. Het typen of sluiten stopt dit.
# Command palette: the title of a reminder draft.
palette-automation-reminder = Stel een herinnering in
# Command palette: the title of an automation draft.
palette-automation-create = Maak een automatisering aan
# Command palette: under a reminder draft. $time is a clock time. The island is Arakun's floating status bar.
palette-automation-rings = Ringen op { $time } op het eiland. Niets is ingesteld totdat je bevestigt.
# Command palette: under an automation draft.
palette-automation-understood = Begrepen als één regel. Niets loopt totdat u bevestigt.
# Command palette: the card that adds a to-do. $text is the to-do.
palette-add-todo = Voeg toe todo: { $text}
# Command palette: under the add to-do card, when the text reads like a reminder with no time. Keep the quoted examples natural for your language.
palette-add-todo-no-time = Geen tijd opgegeven, dus het blijft een taak. Voeg "over 30 min" of "om 5 uur" toe om het te laten ringen.
# Command palette: under the add to-do card.
palette-add-todo-sub = Toont onder To-do hier; Voer in op het tikt het uit.
# Command palette: the card that asks before merging. $number is the pull request's number, $title its title.
palette-merge-title = Samenvoegen #{ $number }: { $title}?
# Command palette: under the merge card. $commit is a short commit hash, $repo the repository (owner/name).
palette-merge-sub = Squash en merge { $commit } op GitHub ({ $repo }). Voer samenvoegingen in, Esc annuleert.
# Command palette: the card of a memory that matches what was typed.
palette-remember = Aramees herinneringen
# Command palette: the cloud agent card before a task is typed.
palette-cloud-title = Stuur naar de cloud agent
# Command palette: under the cloud agent card before a task is typed. Keep “cloud:” as it is: it is what people type.
palette-cloud-empty = Schrijf de taak na "wolk:".
# Command palette: under the cloud agent card's task. arakun-pilot is a product name.
palette-cloud-for = Voor de cloud agent (arakun-pilot)
# Command palette, cloud agent card: before the choice of where the work goes.
palette-cloud-goes-to = Gaat naar
# Command palette, cloud agent card: the choice of the open pull request. $number is its number, $title its title.
palette-cloud-pull = PR #{ $number } · { $title }
# Command palette, cloud agent card: the choice of a new branch.
palette-cloud-new-branch = Nieuwe branch
# Command palette, cloud agent card: after the new branch's name field. main is a git branch name.
palette-cloud-from-main = van hoofdmap
# Command palette footer: the cloud agent's branch field is empty.
palette-cloud-branch-empty = Geef de branch een naam.
# Command palette footer: the cloud agent's branch name is not one git takes.
palette-cloud-branch-bad = Deze branchnaam werkt niet: letters, cijfers, - en /.
# Command palette footer: the cloud agent's branch is main.
palette-cloud-branch-main = De taak kan niet rechtstreeks naar het hoofdgedeelte gaan.
# Command palette footer: the cloud agent card has no task yet. Keep “cloud:” as it is: it is what people type.
palette-cloud-no-task = Schrijf wat de agent moet doen na "wolk:".
# Command palette footer and a notice: the cloud agent took a task.
palette-cloud-sent = Verzonden naar de cloud agent. Het resultaat komt terug als een kaart in GitHub.
# Command palette footer and a notice: the cloud agent took a task. $id is the task's id.
palette-cloud-sent-id = Verzonden naar de cloud agent ({ $id }). Het resultaat komt terug als een kaart op GitHub.
# Command palette: what a screen reader says for a tip of what to type. $lead is what to type, such as ">"; $label says what it does.
palette-type-tip = Type { $lead }: { $label }
# Command palette: when the file list is still loading.
palette-reading-files = Bestanden van het project lezen…
# Command palette: when nothing matches what was typed. Ctrl+Enter is a key; keep it as it is.
palette-nothing-matches = Niets komt overeen. Ctrl+Enter vraagt een agent.

## The actions menu (→)

# Command palette, actions menu: its header. $title is the row the actions are for.
palette-actions-title = Acties · { $title}
# Command palette, actions on a CI run: start an agent session to fix it.
palette-action-fix-with-agent = Repareer met agent
# Command palette, actions on a CI run: open it in the Runs tab.
palette-action-open-in-runs = Openen in Runs
# Command palette, actions on a CI run: run it again.
palette-action-rerun = Herstarten
# Command palette, actions on a CI run: copy its log.
palette-action-copy-log = Logboek kopiëren
# Command palette, actions on a pull request: open it in the GitHub tab.
palette-action-open-in-github-tab = Open in GitHub tab
# Command palette, actions on a pull request: open it in the browser. github.com is a website.
palette-action-open-on-github = Open op github.com
# Command palette, actions on a pull request: copy its link.
palette-action-copy-link = Koppeling kopiëren
# Command palette, actions on a pull request: start an agent session that reviews it.
palette-action-ask-review = Vraag een agent om te reviewen
# Command palette, actions on a pull request: merge it, after a confirmation.
palette-action-merge = Mergen…
# Command palette, actions on a pull request when GitHub is read-only in this Arakun.
palette-action-merge-read-only = Mergen… (alleen-lezen)
# Command palette, actions on a code symbol: open its file at its line.
palette-action-open-at-line = Open op regel
# Command palette, actions menu: open the row.
palette-action-open = Open
# Command palette, actions on a file: start an agent session about it.
palette-action-ask-about = Vraag er iets over
# Command palette, actions on a file: copy its path.
palette-action-copy-path = Pad kopiëren
# Command palette, actions on a session: copy its title.
palette-action-copy-title = Titel kopiëren
# Command palette, actions on a memory: open the Memory tab.
palette-action-open-memory = Geheugen openen
# Command palette, actions on a memory: copy its text.
palette-action-copy = Kopiëren
# Command palette, actions on a memory: start an agent session that uses it.
palette-action-ask-with = Vraag er mee
# Command palette, actions on a branch: open it in the Branches tab.
palette-action-open-in-branches = Openen in branches
# Command palette, actions on a branch: start an agent session on it.
palette-action-new-session-branch = Nieuwe sessie op deze branch
# Command palette, actions on a branch: copy its name.
palette-action-copy-name = Kopieer naam
# Command palette, actions on a setting: open it in Settings.
palette-action-open-in-settings = Open in Instellingen
# Command palette, actions on a setting switch: flip it.
palette-action-toggle = In- of uitschakelen
# Command palette, actions on a card or automation: do it.
palette-action-run = Uitvoeren
# Command palette, actions menu: pin the row to the top of the palette and the sidebar.
palette-action-pin = Vastzetten
# Command palette, actions menu: unpin the row.
palette-action-unpin = Unpin

## Rows selected with Space

# Command palette: the count in the bar over selected rows. $count is how many.
palette-selected = { $count } geselecteerd
# Command palette footer: how many rows are selected. $marked and $total are numbers.
palette-selected-of = { $marked } van { $total } geselecteerd
# Command palette, selected sessions: summarize them.
palette-bulk-summarize = Summarize
# Command palette, selected rows: pin them.
palette-bulk-pin = Vastzetten
# Command palette, selected rows: copy them.
palette-bulk-copy = Kopiëren
# Command palette, selected rows: open each one.
palette-bulk-open-all = Alles openen

## The footer

# Command palette footer, after ↑ ↓: move the selection.
palette-hint-move = verplaats
# Command palette footer, after ↵: open the row.
palette-hint-open = Open
# Command palette footer, after →: show the row's actions.
palette-hint-actions = acties
# Command palette footer, after ↵: run the action.
palette-hint-run = uitvoeren
# Command palette footer, after ←: back out of the actions menu or a page.
palette-hint-back = achterkant
# Command palette footer, after Space: select the row.
palette-hint-select = selecteren
# Command palette footer, after Ctrl+A: select all rows.
palette-hint-all = alle
# Command palette footer, after Esc: clear the selection.
palette-hint-clear = Wis
# Command palette footer, after Tab: continue the quick answer in a real session.
palette-hint-keep-chatting = blijven chatten
# Command palette footer, after Ctrl+C: copy the quick answer.
palette-hint-copy-answer = Antwoord kopiëren
# Command palette footer, after ↵: confirm the draft.
palette-hint-confirm = Bevestigen
# Command palette footer, after Esc: cancel.
palette-hint-cancel = Annuleren
# Command palette footer, after ↵: send the question to Claude.
palette-hint-ask-claude = vraag Claude
# Command palette footer, after ↵: have Claude read the sentence as an automation.
palette-hint-read-automation = als een automatisering lezen
# Command palette footer, after Ctrl+↵: start an agent session with what was typed.
palette-hint-ask-agent = vraag een agent
# Command palette footer, after ↵: send the cloud task.
palette-hint-send = verzenden
# Command palette footer, after Tab: switch the cloud task between the pull request and a new branch.
palette-hint-pull-or-branch = PR of nieuwe branch
# Command palette footer, after ↵: merge the pull request.
palette-hint-merge = samenvoegen
# Command palette footer, after →: go into a project or person.
palette-hint-go-in = ga binnen
# Command palette footer, after ⌫: leave the page.
palette-hint-up-level = één niveau omhoog
# Command palette footer, after ↵: flip the setting.
palette-hint-toggle = schakelen
# Command palette footer, after Tab: switch the filter tab.
palette-hint-filter = filteren
# Command palette footer, after Alt+P: pin the row.
palette-hint-pin = vastmaken
# Command palette footer: before the quick answer's model and size. $model is the model's name, $tokens a number.
palette-tokens =
    { $model } · { $tokens ->
        [one] 1 token
       *[other] { $tokens } tokens
    }
# Command palette footer, under a draft.
palette-footer-nothing-runs = Niets loopt tot u bevestigt
# Command palette footer, under an offer to ask Claude.
palette-footer-nothing-sent = Er wordt niets verzonden totdat u op Enter drukt
# Command palette footer, under the cloud agent card.
palette-footer-nothing-goes = Niets gaat tot u op Enter drukt
# Command palette footer: how many actions the menu has. $count is the number, $shown the same number with separators.
palette-count-actions =
    { $count ->
        [one] 1 actie
       *[other] { $shown } acties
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
        [one] 1 instelling
       *[other] { $shown } instellingen
    }

## The preview pane on the right

# Command palette preview: when no row is selected.
palette-preview-nothing = Niets geselecteerd
# Command palette preview: a session's state, an agent at work.
palette-status-working = Werken
# Command palette preview: a session's state, waiting on the person.
palette-status-needs-you = Heeft je nodig
# Command palette preview: a session's state, stopped on an error; also a failed CI run.
palette-status-failed = Mislukt
# Command palette preview: a session's state, nothing happening.
palette-status-idle = Inactief
# Command palette preview of a session: the label under the number of lines added.
palette-stat-lines = Lijnen
# Command palette preview of a session: the label under the number of lines removed.
palette-stat-removed = verwijderd
# Command palette preview of a session: the label under the number of files changed.
palette-stat-files = bestanden
# Command palette preview of a session: the label under what it cost.
palette-stat-cost = kosten
# Command palette preview of a pull request: when it was opened. $when is a time ago, such as "3d".
palette-pull-opened = { $when } geopend
# Command palette preview of a pull request: the label of its author.
palette-prop-author = Auteur
# Command palette preview of a pull request: the label of its CI checks.
palette-prop-checks = Controles
# Command palette preview of a pull request: the label of whether it can merge.
palette-prop-merge = Samenvoegen
# Command palette preview of a pull request: the label of its lines and files changed.
palette-prop-changes = Veranderingen
# Command palette preview of a pull request: after the lines added and removed. $count is how many files changed.
palette-changes-files =
    · { $count ->
        [one] 1 bestand
       *[other] { $count } bestanden
    }
# Command palette preview, after →: show the row's actions.
palette-preview-hint-actions = acties
# Command palette preview, after ↵: open the row.
palette-preview-hint-open = Open
# Command palette preview of a person: the label under how many pull requests wait on you.
palette-person-for-you = voor jou
# Command palette preview of a person: the label under how many of your pull requests wait on them.
palette-person-waiting = wachten op hen
# Command palette preview of a person: the label under how many pull requests they have open.
palette-person-open = Open
# Command palette preview of a person, after →: list their pull requests.
palette-preview-hint-their-pulls = hun pull requests
# Command palette preview of a CI run: the label of its commit.
palette-prop-commit = Vastleggen
# Command palette preview of a CI run, after →: what its actions are.
palette-preview-hint-run-actions = fix, opnieuw uitvoeren, kopieer log
# Command palette preview of a command: the label of its keyboard shortcut.
palette-prop-shortcut = Snelkoppeling
# Command palette preview of a command: the label of the arakun command line that does the same.
palette-prop-cli = CLI
# Command palette preview: the small label over a command.
palette-eyebrow-command = commando
# Command palette preview: the small label over a view (a tab of the app).
palette-eyebrow-view = Bekijken
# Command palette preview, after Ctrl+P: pin the row.
palette-preview-hint-pin = vastmaken
# Command palette preview of a setting switch: the label before the key that flips it.
palette-prop-toggle = Omschakelen
# Command palette preview of a setting switch: the label of whether it is on.
palette-prop-status = status
# Command palette preview of a setting switch that is on.
palette-setting-on = op
# Command palette preview of a setting switch that is off.
palette-setting-off = UIT
# Command palette preview of a setting that is not a switch: the label before the key that opens it.
palette-prop-open-in-settings = Open in Instellingen
# Command palette preview of a project: the label of its branch.
palette-prop-branch = Filiaal
# Command palette preview of a project: the label of how many environments it has.
palette-prop-environments = Omgevingen
# Command palette preview of a project: the label of how many sessions it has.
palette-prop-sessions = Sessies
# Command palette preview of a project, after →: go into it.
palette-preview-hint-go-in = ga binnen
# Command palette preview of a branch: the small label over it. $project is the project's name.
palette-eyebrow-branch = { $project } · branch
# Command palette preview of a branch, after ↵: open it in the Branches tab.
palette-preview-hint-open-in-branches = openen in branches
# Command palette preview of a memory: the label of its kind, such as "fact".
palette-prop-kind = Vriendelijk
# Command palette preview of a memory: the label of the files it is about.
palette-prop-files = Bestanden
# Command palette preview of a memory: the label of how often it was used.
palette-prop-used = Gebruikt
# Command palette preview of a memory: how often it was used. $count is a number.
palette-used-times =
    { $count ->
        [one] 1 keer
       *[other] { $count } keer
    }
# Command palette preview of a memory: the small label over it. $id is its id, $scope says whose it is, $age how old it is (such as "3d").
palette-eyebrow-memory = geheugen { $id } · { $scope } · { $age}
# Command palette preview of a memory: its scope, when it belongs to the project.
palette-memory-scope-project = project
# Command palette preview of a memory: its scope, when it belongs to every project.
palette-memory-scope-global = globaal
# Command palette preview of a file: the small label over it. $path is the file, $count its number of lines, $shown the same number with separators.
palette-eyebrow-file =
    { $path } · { $count ->
        [one] 1 regel
       *[other] { $shown } lijnen
    }
# Command palette preview of a file, while it is read.
palette-preview-reading = Lezen…
# Command palette preview of a file that cannot be shown.
palette-preview-no-file = Geen voorbeeld voor dit bestand
# Command palette preview of a file, after ↵: open it at the line found.
palette-preview-hint-open-at-line = open in regel
# Command palette preview of a file, after →: start an agent session about it.
palette-preview-hint-ask-about = vraag er over
# Command palette preview of a GitHub link on the clipboard that is not in the GitHub tab.
palette-preview-clip-unknown = Nog niet in je GitHub wachtrij: Voer deze open in het GitHub tabblad.
# Command palette preview of the ask card. $model is the agent or model.
palette-preview-ask-title = Nieuwe sessie met { $model}
# Command palette preview of the ask card.
palette-preview-ask-text = Start een sessie met wat je hebt getypt als eerste bericht. Er wordt niets verzonden totdat je op Enter drukt.
# Command palette preview of a quick answer about a failed CI run: the small label over it. $id is the run's number, $branch its branch.
palette-eyebrow-run = draaien #{ $id } · { $branch}
# Command palette preview of a quick answer: the small label over it. $model is the model's name.
palette-eyebrow-quick = snel antwoord · { $model}
# Command palette preview of a quick answer.
palette-preview-quick-text = Een kort antwoord van een klein model, met wat Arafat al weet. Tab blijft chatten in een echte sessie.
# Command palette preview of the quick answer offer: its title.
palette-preview-quick-offer-title = Vraag Claude om een kort antwoord
# Command palette preview of the quick answer offer: what is sent where. Anthropic, Claude Code and Claude are names.
palette-preview-quick-offer-text = Voer de vraag in, de herinneringen die ermee overeenkomen en de mislukte CI die deze branch uitvoert naar Anthropic via Claude Code, over uw Claude account. Er wordt eerst niets verzonden.
# Command palette preview of the automation offer: the small label over it. $model is the model's name.
palette-eyebrow-automation-model = automatisering · { $model}
# Command palette preview of the automation offer: its title.
palette-preview-automation-offer-title = Lees het als een automatisering
# Command palette preview of the automation offer: what is sent where. Anthropic and Claude Code are names.
palette-preview-automation-offer-text = Voer de zin en de titels van je sessie in naar Anthropic via Claude Code, die het als regel leest. U bevestigt nog steeds de regel voordat hij wacht. Er wordt nog niets verzonden.
# Command palette preview of an automation draft: the label of the pull request's checks it watches.
palette-prop-watching = Bekijken
# Command palette preview of an automation draft: the checks it watches. $total is how many checks, $passed how many passed.
palette-watching-checks =
    { $total ->
        [one] 1 check
       *[other] { $total } controleert
    } · { $passed }/{ $total } doorgegeven
# Command palette preview of an automation draft: the label of who must approve before it can merge.
palette-prop-needs = Behoeften
# Command palette preview of an automation draft: the label of how it merges.
palette-prop-merge-method = Samenvoegen methode
# Command palette preview of an automation draft: the merge method. $method is a git word, such as squash.
palette-merge-method-default = { $method } (repo standaard)
# Command palette preview of a reminder draft: the label of when it rings.
palette-prop-rings = Ringen
# Command palette preview of an automation draft: the label of when it stops waiting.
palette-prop-expires = Verloopt
# Command palette preview of an automation draft: when it stops waiting. $hours is a number of hours.
palette-expires-in = in { $hours } u
# Command palette preview of a reminder draft: the small label over it.
palette-eyebrow-reminder-draft = herinnering · concept
# Command palette preview of an automation draft: the small label over it.
palette-eyebrow-automation-draft = automatisering · concept
# Command palette preview of an automation draft.
palette-preview-automation-text = Het toont in Automations en u kunt het daar of hier annuleren.
# Command palette preview of a to-do draft: the small label over it.
palette-eyebrow-todo-draft = te doen · ontwerp
# Command palette preview of a to-do draft. Keep “to-do” as it is: it is what people type.
palette-preview-todo-text = Noteer in je todos. Typ "naar" hier om ze te zien.
# Command palette preview of a cloud task that goes to the open pull request. $number is its number, $title its title.
palette-preview-cloud-pull = Werkt op je pull request #{ $number } ({ $title }) en duwt de commits daar.
# Command palette preview of a cloud task that goes to a new branch. main is a git branch name.
palette-preview-cloud-branch = Opent een nieuwe tak van hoofd; het laat een pull-aanvraag achter bij het werk.
# Command palette preview of a cloud task: the small label over it. arakun-pilot is a product name.
palette-eyebrow-cloud = arakun-pilot · task
# Command palette preview of a cloud task.
palette-preview-cloud-text = Werkt in de cloud, niet op deze machine. Wanneer dit voltooid is, komt het resultaat terug als een kaart in het GitHub tabblad.
# Command palette preview of the merge card.
palette-preview-merge-text = Samenvoegen van schrijvingen naar GitHub. Voer squashes in en combineert de commit die hier wordt weergegeven en zegt waarom GitHub weigert.
# Command palette preview of an error on the clipboard: the small label over it. $count is how many lines it has.
palette-eyebrow-clipboard =
    klembord · { $count ->
        [one] 1 regel
       *[other] { $count } regels
    }
# Command palette preview of an error on the clipboard: what Enter does.
palette-preview-error-hint = Voer een sessie in met de fout en het bestand als context
# Command palette › Automation card: the short capital word before the trigger, as in "WHEN checks pass".
palette-card-when = WAAROM
# Command palette › Automation card: the short capital word before the first step.
palette-card-do = DOOD
# Command palette › Automation card: the short capital word before each later step.
palette-card-then = DAN
