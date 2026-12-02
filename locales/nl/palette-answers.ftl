# English source for the command palette's tips, quick answers, automations,
# reminders and to-dos. Crowdin translates it into locales/<locale>/.
# Every key starts with its area and has a comment that says where it shows.
# What a person types into the palette stays English: the palette reads English
# sentences, so examples such as "remind me in 20 min to stretch" are not here.


## Tips under an empty palette

# Command palette › Tips: what typing > lists.
palette-tip-commands = Opdrachten
# Command palette › Tips: what typing / lists.
palette-tip-files = Bestanden en symbolen
# Command palette › Tips: what typing : lists.
palette-tip-settings = Instellingen
# Command palette › Tips: what typing @ lists.
palette-tip-people = Mensen
# Command palette › Tips: what typing # lists.
palette-tip-pulls = Pull requests
# Command palette › Tips: typing @opus and a question asks that model.
palette-tip-ask-model = Vraag een model
# Command palette › Tips: typing cloud: and a task sends it to the cloud agent.
palette-tip-cloud = Stuur naar de cloud agent
# Command palette › Tips: a sentence with "when" makes an automation.
palette-tip-automations = Automatisering
# Command palette › Tips: a sentence with "remind" sets a reminder or a timer.
palette-tip-reminders = Herinneringen en timers
# Command palette › Tips: typing to-do: adds a to-do.
palette-tip-todos = To-dos
# Command palette › Tips, after the keys Ctrl and Enter: what they do with the text typed.
palette-tip-key-ask = vraag een agent
# Command palette › Tips, after the right arrow key: what it opens.
palette-tip-key-actions = acties van een rij
# Command palette › Tips, after the Space key: what it does to rows.
palette-tip-key-select = selecteer meerdere

## Quick answers

# Command palette › Quick answer: a memory the answer read, under the answer. $id is the memory's number, like #325.
palette-answer-source-memory = geheugen { $id}
# Command palette › Quick answer: the error when the API failed and gave no reason.
palette-answer-api-failed = de API is mislukt
# Command palette › Quick answer: the error when Claude Code failed and gave no reason.
palette-answer-failed = Claude Code mislukt
# Command palette › Quick answer: the error when Claude Code printed nothing.
palette-answer-no-output = geen uitvoer
# Command palette › Automations: the error when Claude Code ended without an answer to read the sentence as a rule.
palette-answer-no-answer = Claude Code gaf geen antwoord
# Command palette › Automations: the error when the model's answer was not JSON. $error is the parser's message, in English.
palette-answer-not-json = niet JSON: { $error}
# Command palette › Quick answer: the error when Claude Code ran past its time limit. $seconds is the limit; "s" is seconds.
palette-answer-too-slow = Claude Code duurde langer dan { $seconds } s, dus het werd gestopt.
# Command palette › Quick answer: the error when Claude Code could not be given the helper that hands it its key. $error is the system's message, in English.
palette-answer-no-key-helper = kon Claude Code zijn belangrijkste helper ({ $error }) niet overhandigen.
# Command palette › Quick answer: the error when Claude Code could not start. $error is the system's message, in English.
palette-answer-no-start = Kan Claude Code ({ $error }) niet starten
# Command palette › Quick answer: what to do when Claude Code is not installed. `claude /login` is a command; keep it as it is.
palette-answer-no-claude-code = Snelle antwoorden via Claude Code: installeer het, log vervolgens in met `claude /login` of installeer een API-sleutel.
# Command palette › Quick answer: the error when Claude Code exited before the answer was finished.
palette-answer-cut-short = Claude Code is gestopt zonder het antwoord af te ronden.
# Command palette › Quick answer: the error when Claude Code exited with an error before the answer was finished. $code is the exit code, a number.
palette-answer-cut-short-code = Claude Code stopte met exit code { $code } voordat het antwoord klaar werd.
# Command palette › Quick answer: the error when Claude Code was stopped before the answer was finished.
palette-answer-cut-short-stopped = De Claude Code werd stopgezet voordat het antwoord klaar was.

## Automations: what a rule waits for

# Automations: what a rule waits for. $number is the pull request's number.
palette-rule-trigger-checks-pass = #{ $number } controles pas
# Automations: what a rule waits for. $number is the pull request's number.
palette-rule-trigger-merged = #{ $number } is samengevoegd
# Automations: what a rule waits for. $branch is a git branch name.
palette-rule-trigger-ci-failed = CI mislukt op { $branch}
# Automations: what a rule waits for. $title is the agent session's title.
palette-rule-trigger-session = “{ $title }” is klaar
# Automations: what a reminder waits for. $time is a time like 17:05 or "tomorrow 09:00".
palette-rule-trigger-at = Bij { $time}

## Automations: what a rule does

# Automations: a step that merges the pull request with a merge commit.
palette-rule-step-merge = Samenvoegen
# Automations: a step that rebases the pull request and merges it.
palette-rule-step-rebase = Herbouwen en samenvoegen
# Automations: a step that squashes the pull request and merges it.
palette-rule-step-squash = Squash en samenvoegen
# Automations: a step that shows a notice on the island at the top of the window.
palette-rule-step-notify = Bericht op het eiland
# Automations: a step that runs a command. $command is a shell command; keep the backticks.
palette-rule-step-run = Voer `{ $command }` uit
# Automations: a step that starts an agent session. $prompt is what the agent is asked.
palette-rule-step-agent = Vraag een agent: { $prompt}

## Automations: what a waiting rule says

# Automations dialog: a rule's status while the pull request is read. $number is the pull request's number.
palette-rule-wait-pull-loading = Wachten op #{ $number } om te laden
# Automations dialog: a rule's status when the pull request was merged already. $number is the pull request's number.
palette-rule-wait-already-merged = #{ $number } is al samengevoegd
# Automations dialog: a rule's status when the pull request is closed. $number is the pull request's number.
palette-rule-wait-closed = #{ $number } is gesloten
# Automations dialog: a rule's status when the pull request's checks failed.
palette-rule-wait-checks-failed = Controle mislukt
# Automations dialog: a rule's status while the pull request's checks run.
palette-rule-wait-checks = Wachten op controles
# Automations dialog: a rule's status until the pull request is merged. $number is the pull request's number.
palette-rule-wait-merge = Wachten op samenvoegen van #{ $number}
# Automations dialog: a rule's status when it was saved without its project. $branch is a git branch name.
palette-rule-wait-no-project = Er is geen project mee opgeslagen; voeg het opnieuw toe aan { $branch}
# Automations dialog: a rule's status while it watches CI. $branch is a git branch name.
palette-rule-wait-ci = CI kijken op { $branch}
# Automations dialog: a rule's status while the agent session it waits for works.
palette-rule-wait-session-working = Sessie werkt
# Automations dialog: a rule's status until the agent session it waits for starts working.
palette-rule-wait-session-start = Wachten op start van de sessie
# Automations dialog: a rule's status when the agent session it waits for is gone.
palette-rule-wait-session-missing = Sessie niet gevonden
# Automations dialog: a reminder's status. $time is a time like 17:05 or "tomorrow 09:00".
palette-rule-wait-rings = Ringen op { $time}
# Automations dialog: why a rule can't merge the pull request yet.
palette-rule-blocker-conflicts = Conflict met de basis branch
# Automations dialog: why a rule can't merge the pull request yet. $name is the GitHub login of the reviewer.
palette-rule-blocker-review-from = { $name } heeft goedkeuring nodig
# Automations dialog: why a rule can't merge the pull request yet.
palette-rule-blocker-review = Heeft een goedkeuring nodig
# Automations dialog: why a rule can't merge the pull request yet.
palette-rule-blocker-changes = Wijzigingen zijn aangevraagd
# Automations dialog: why a rule failed when its project folder was deleted. $folder is the folder's path.
palette-rule-folder-gone = map is verdwenen: { $folder}
# Automations dialog: why a rule failed when it was saved without a folder to run in.
palette-rule-no-folder = er is geen map mee opgeslagen
# Automations dialog: why a rule failed when Arakun was closed while it ran.
palette-rule-interrupted = Arakun je sluiten voordat de stappen afgelopen waren

## Automations: notices and names

# Notice when a rule fires: the pull request's checks passed. $number is the pull request's number.
palette-rule-notice-checks-passed = #{ $number }: controles doorgegeven
# Notice when a rule fires: the pull request was merged. $number is the pull request's number.
palette-rule-notice-merged = #{ $number } is samengevoegd
# Notice when a rule fires: CI failed. $branch is a git branch name.
palette-rule-notice-ci-failed = CI is mislukt op { $branch}
# Notice when a rule fires: the agent session finished. $title is the session's title.
palette-rule-notice-session = “{ $title }” voltooid
# Reminders: the title of a reminder's notice and of a reminder without a message.
palette-rule-reminder = Herinnering
# Reminders: the title of a reminder's notice when it rings late because Arakun was closed. $time is when it should have rung, like 17:05.
palette-rule-reminder-missed = Herinnering (gemist op { $time})
# Reminders: the message of a timer that was set without one.
palette-rule-times-up = Tijd is omhoog
# Automations: a rule's name. $number is the pull request's number; "green" means its checks passed.
palette-rule-title-merge-when-green = Wanneer groen samenvoegen #{ $number}
# Automations: a rule's name. $number is the pull request's number; "green" means its checks passed.
palette-rule-title-when-green = Wanneer #{ $number } groen is
# Automations: a rule's name. $number is the pull request's number.
palette-rule-title-when-merged = Wanneer #{ $number } samengevoegd
# Automations: a rule's name. $branch is a git branch name.
palette-rule-title-when-ci-fails = Wanneer CI mislukt op { $branch}
# Automations: a rule's name. $title is the agent session's title.
palette-rule-title-when-session = Wanneer “{ $title }” is klaar
# Reminders: a reminder's name. $text is what to remember, as the person typed it.
palette-rule-title-reminder = Herinnering: { $text}
# Reminders: a time tomorrow. $time is a time like 09:00.
palette-rule-clock-tomorrow = morgen { $time}
# Reminders: a time yesterday, for a reminder that rang late. $time is a time like 09:00.
palette-rule-clock-yesterday = gisteren { $time}

## Automations read by the model: why the palette did not take the model's answer

# Command palette: the model did not read the sentence as an automation.
palette-rule-error-not-automation = geen automatisering
# Command palette: the model's rule waits for a pull request but gave no number.
palette-rule-error-pull-number = een pull-aanvraag moet zijn nummer hebben
# Command palette: the rule waits for a pull request, but the project is not on GitHub.
palette-rule-error-no-repo = dit project heeft geen GitHub repository
# Command palette: the model's rule waits for CI but gave no branch.
palette-rule-error-ci-branch = een CI trigger vereist een filiaal
# Command palette: the model's rule waits for an agent session that does not exist.
palette-rule-error-no-session = geen sessie met die naam
# Command palette: the model's reminder has no time.
palette-rule-error-reminder-minutes = een herinnering heeft vanaf nu minuten nodig
# Command palette: the model's rule waits for something unknown. $kind is the model's word for it, in quotes.
palette-rule-error-unknown-trigger = onbekende trigger { $kind}
# Command palette: the model's answer had no list of steps.
palette-rule-error-steps-list = stappen moeten een lijst zijn
# Command palette: the model's rule merges, but does not wait for checks to pass.
palette-rule-error-merge-needs-checks = alleen een checks-pass regel kan samenvoegen
# Command palette: the model's rule has a step that is unknown or empty. $kind is the model's word for it, in quotes.
palette-rule-error-bad-step = slechte stap { $kind}
# Command palette: the model's rule has no steps or too many.
palette-rule-error-step-count = een regel heeft een tot vier stappen nodig
