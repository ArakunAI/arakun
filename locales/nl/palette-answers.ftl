# English source for the command palette's tips, quick answers, automations,
# reminders and to-dos. Crowdin translates it into locales/<locale>/.
# Every key starts with its area and has a comment that says where it shows.
# What a person types into the palette stays English: the palette reads English
# sentences, so examples such as "remind me in 20 min to stretch" are not here.


## Tips under an empty palette

# Command palette › Tips: what typing > lists.
palette-tip-commands = Commands
# Command palette › Tips: what typing / lists.
palette-tip-files = Files and symbols
# Command palette › Tips: what typing : lists.
palette-tip-settings = Settings
# Command palette › Tips: what typing @ lists.
palette-tip-people = People
# Command palette › Tips: what typing # lists.
palette-tip-pulls = Pull requests
# Command palette › Tips: typing @opus and a question asks that model.
palette-tip-ask-model = Ask a model
# Command palette › Tips: typing cloud: and a task sends it to the cloud agent.
palette-tip-cloud = Send to the cloud agent
# Command palette › Tips: a sentence with "when" makes an automation.
palette-tip-automations = Automations
# Command palette › Tips: a sentence with "remind" sets a reminder or a timer.
palette-tip-reminders = Reminders and timers
# Command palette › Tips: typing to-do: adds a to-do.
palette-tip-todos = To-dos
# Command palette › Tips, after the keys Ctrl and Enter: what they do with the text typed.
palette-tip-key-ask = ask an agent
# Command palette › Tips, after the right arrow key: what it opens.
palette-tip-key-actions = a row's actions
# Command palette › Tips, after the Space key: what it does to rows.
palette-tip-key-select = select several

## Quick answers

# Command palette › Quick answer: a memory the answer read, under the answer. $id is the memory's number, like #325.
palette-answer-source-memory = memory { $id }
# Command palette › Quick answer: the error when the API failed and gave no reason.
palette-answer-api-failed = the API failed
# Command palette › Quick answer: the error when Claude Code failed and gave no reason.
palette-answer-failed = Claude Code failed
# Command palette › Quick answer: the error when Claude Code printed nothing.
palette-answer-no-output = no output
# Command palette › Automations: the error when Claude Code ended without an answer to read the sentence as a rule.
palette-answer-no-answer = Claude Code gave no answer
# Command palette › Automations: the error when the model's answer was not JSON. $error is the parser's message, in English.
palette-answer-not-json = not JSON: { $error }
# Command palette › Quick answer: the error when Claude Code ran past its time limit. $seconds is the limit; "s" is seconds.
palette-answer-too-slow = Claude Code took longer than { $seconds } s, so it was stopped.
# Command palette › Quick answer: the error when Claude Code could not be given the helper that hands it its key. $error is the system's message, in English.
palette-answer-no-key-helper = could not hand Claude Code its key helper ({ $error })
# Command palette › Quick answer: the error when Claude Code could not start. $error is the system's message, in English.
palette-answer-no-start = could not start Claude Code ({ $error })
# Command palette › Quick answer: what to do when Claude Code is not installed. `claude /login` is a command; keep it as it is.
palette-answer-no-claude-code = Quick answers go through Claude Code: install it, then sign in with `claude /login` or set up an API key.
# Command palette › Quick answer: the error when Claude Code exited before the answer was finished.
palette-answer-cut-short = Claude Code stopped without finishing the answer.
# Command palette › Quick answer: the error when Claude Code exited with an error before the answer was finished. $code is the exit code, a number.
palette-answer-cut-short-code = Claude Code stopped with exit code { $code } before finishing the answer.
# Command palette › Quick answer: the error when Claude Code was stopped before the answer was finished.
palette-answer-cut-short-stopped = Claude Code was stopped before finishing the answer.

## Automations: what a rule waits for

# Automations: what a rule waits for. $number is the pull request's number.
palette-rule-trigger-checks-pass = #{ $number } checks pass
# Automations: what a rule waits for. $number is the pull request's number.
palette-rule-trigger-merged = #{ $number } is merged
# Automations: what a rule waits for. $branch is a git branch name.
palette-rule-trigger-ci-failed = CI fails on { $branch }
# Automations: what a rule waits for. $title is the agent session's title.
palette-rule-trigger-session = “{ $title }” finishes
# Automations: what a reminder waits for. $time is a time like 17:05 or "tomorrow 09:00".
palette-rule-trigger-at = At { $time }

## Automations: what a rule does

# Automations: a step that merges the pull request with a merge commit.
palette-rule-step-merge = Merge
# Automations: a step that rebases the pull request and merges it.
palette-rule-step-rebase = Rebase and merge
# Automations: a step that squashes the pull request and merges it.
palette-rule-step-squash = Squash and merge
# Automations: a step that shows a notice on the island at the top of the window.
palette-rule-step-notify = Notify on the island
# Automations: a step that runs a command. $command is a shell command; keep the backticks.
palette-rule-step-run = Run `{ $command }`
# Automations: a step that starts an agent session. $prompt is what the agent is asked.
palette-rule-step-agent = Ask an agent: { $prompt }

## Automations: what a waiting rule says

# Automations dialog: a rule's status while the pull request is read. $number is the pull request's number.
palette-rule-wait-pull-loading = Waiting for #{ $number } to load
# Automations dialog: a rule's status when the pull request was merged already. $number is the pull request's number.
palette-rule-wait-already-merged = #{ $number } is already merged
# Automations dialog: a rule's status when the pull request is closed. $number is the pull request's number.
palette-rule-wait-closed = #{ $number } is closed
# Automations dialog: a rule's status when the pull request's checks failed.
palette-rule-wait-checks-failed = Checks failed
# Automations dialog: a rule's status while the pull request's checks run.
palette-rule-wait-checks = Waiting for checks
# Automations dialog: a rule's status until the pull request is merged. $number is the pull request's number.
palette-rule-wait-merge = Waiting for #{ $number } to merge
# Automations dialog: a rule's status when it was saved without its project. $branch is a git branch name.
palette-rule-wait-no-project = No project was saved with it; add it again to watch { $branch }
# Automations dialog: a rule's status while it watches CI. $branch is a git branch name.
palette-rule-wait-ci = Watching CI on { $branch }
# Automations dialog: a rule's status while the agent session it waits for works.
palette-rule-wait-session-working = Session is working
# Automations dialog: a rule's status until the agent session it waits for starts working.
palette-rule-wait-session-start = Waiting for the session to start
# Automations dialog: a rule's status when the agent session it waits for is gone.
palette-rule-wait-session-missing = Session not found
# Automations dialog: a reminder's status. $time is a time like 17:05 or "tomorrow 09:00".
palette-rule-wait-rings = Rings at { $time }
# Automations dialog: why a rule can't merge the pull request yet.
palette-rule-blocker-conflicts = Conflicts with the base branch
# Automations dialog: why a rule can't merge the pull request yet. $name is the GitHub login of the reviewer.
palette-rule-blocker-review-from = Needs { $name }'s approval
# Automations dialog: why a rule can't merge the pull request yet.
palette-rule-blocker-review = Needs an approval
# Automations dialog: why a rule can't merge the pull request yet.
palette-rule-blocker-changes = Changes were requested
# Automations dialog: why a rule failed when its project folder was deleted. $folder is the folder's path.
palette-rule-folder-gone = folder is gone: { $folder }
# Automations dialog: why a rule failed when it was saved without a folder to run in.
palette-rule-no-folder = no folder was saved with it
# Automations dialog: why a rule failed when Arakun was closed while it ran.
palette-rule-interrupted = Arakun closed before its steps finished

## Automations: notices and names

# Notice when a rule fires: the pull request's checks passed. $number is the pull request's number.
palette-rule-notice-checks-passed = #{ $number }: checks passed
# Notice when a rule fires: the pull request was merged. $number is the pull request's number.
palette-rule-notice-merged = #{ $number } was merged
# Notice when a rule fires: CI failed. $branch is a git branch name.
palette-rule-notice-ci-failed = CI failed on { $branch }
# Notice when a rule fires: the agent session finished. $title is the session's title.
palette-rule-notice-session = “{ $title }” finished
# Reminders: the title of a reminder's notice and of a reminder without a message.
palette-rule-reminder = Reminder
# Reminders: the title of a reminder's notice when it rings late because Arakun was closed. $time is when it should have rung, like 17:05.
palette-rule-reminder-missed = Reminder (missed at { $time })
# Reminders: the message of a timer that was set without one.
palette-rule-times-up = Time's up
# Automations: a rule's name. $number is the pull request's number; "green" means its checks passed.
palette-rule-title-merge-when-green = Merge #{ $number } when green
# Automations: a rule's name. $number is the pull request's number; "green" means its checks passed.
palette-rule-title-when-green = When #{ $number } is green
# Automations: a rule's name. $number is the pull request's number.
palette-rule-title-when-merged = When #{ $number } merges
# Automations: a rule's name. $branch is a git branch name.
palette-rule-title-when-ci-fails = When CI fails on { $branch }
# Automations: a rule's name. $title is the agent session's title.
palette-rule-title-when-session = When “{ $title }” finishes
# Reminders: a reminder's name. $text is what to remember, as the person typed it.
palette-rule-title-reminder = Reminder: { $text }
# Reminders: a time tomorrow. $time is a time like 09:00.
palette-rule-clock-tomorrow = tomorrow { $time }
# Reminders: a time yesterday, for a reminder that rang late. $time is a time like 09:00.
palette-rule-clock-yesterday = yesterday { $time }

## Automations read by the model: why the palette did not take the model's answer

# Command palette: the model did not read the sentence as an automation.
palette-rule-error-not-automation = not an automation
# Command palette: the model's rule waits for a pull request but gave no number.
palette-rule-error-pull-number = a pull request trigger needs its number
# Command palette: the rule waits for a pull request, but the project is not on GitHub.
palette-rule-error-no-repo = this project has no GitHub repository
# Command palette: the model's rule waits for CI but gave no branch.
palette-rule-error-ci-branch = a CI trigger needs a branch
# Command palette: the model's rule waits for an agent session that does not exist.
palette-rule-error-no-session = no session by that name
# Command palette: the model's reminder has no time.
palette-rule-error-reminder-minutes = a reminder needs minutes from now
# Command palette: the model's rule waits for something unknown. $kind is the model's word for it, in quotes.
palette-rule-error-unknown-trigger = unknown trigger { $kind }
# Command palette: the model's answer had no list of steps.
palette-rule-error-steps-list = steps must be a list
# Command palette: the model's rule merges, but does not wait for checks to pass.
palette-rule-error-merge-needs-checks = only a checks-pass rule can merge
# Command palette: the model's rule has a step that is unknown or empty. $kind is the model's word for it, in quotes.
palette-rule-error-bad-step = bad step { $kind }
# Command palette: the model's rule has no steps or too many.
palette-rule-error-step-count = a rule needs one to four steps
