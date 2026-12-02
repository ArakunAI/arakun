# English source for the setup a new user walks through. Crowdin translates it into locales/<locale>/.
# Every key starts with its area and has a comment that says where it shows.

## The steps

# Onboarding › step bar: the name of the welcome step.
onboarding-step-welcome = Welcome
# Onboarding › step bar: the name of the step that picks the agent for new sessions.
onboarding-step-agents = Agents
# Onboarding › step bar: the name of the step that adds the first project.
onboarding-step-project = Project
# Onboarding › step bar: the name of the step that picks colors and the sidebar layout.
onboarding-step-look = Look
# Onboarding › step bar: the name of the step about GitHub, the phone and crash reports.
onboarding-step-connect = Connect

# Onboarding › footer: the button that goes on to the Agents step.
onboarding-next-agents = Next: Agents
# Onboarding › footer: the button that goes on to the Project step.
onboarding-next-project = Next: Project
# Onboarding › footer: the button that goes on to the Look step.
onboarding-next-look = Next: Look
# Onboarding › footer: the button that goes on to the Connect step.
onboarding-next-connect = Next: Connect

# Onboarding › Welcome: the big heading under the raccoon.
onboarding-welcome-title = Welcome to Arakun
# Onboarding › Agents: the heading of the step.
onboarding-agents-title = Which agent starts new sessions?
# Onboarding › Agents: the line under the heading.
onboarding-agents-blurb = Arakun runs the agents you already have. You can switch for any session later.
# Onboarding › Project: the heading of the step for someone new.
onboarding-project-title = Where do you work?
# Onboarding › Project: the heading of the step when the setup is opened again and a project exists.
onboarding-project-title-again = Add another project
# Onboarding › Project: the line under the heading.
onboarding-project-blurb = Pick a git repository. Every branch you work on gets its own environment, with its own agents, terminals and browser.
# Onboarding › Look: the heading of the step.
onboarding-look-title = Make it yours
# Onboarding › Look: the line under the heading.
onboarding-look-blurb = The window changes as you pick. Corners, spacing and the rest are in Settings.
# Onboarding › Connect: the heading of the step.
onboarding-connect-title = Anything outside this machine?
# Onboarding › Connect: the line under the heading. "All three" are GitHub, the phone and crash reports.
onboarding-connect-blurb = All three are optional. Each one can wait, and each one is in Settings later.

## The bar and the footer

# Onboarding › top bar: the button that leaves the setup the first time, before it is done.
onboarding-skip = Skip setup
# Onboarding › top bar: the button that closes a setup opened again from the palette.
onboarding-close = Close
# Onboarding › top bar: the title at the left of the bar.
onboarding-bar-title = Set up Arakun
# Onboarding › step bar: the answer of the Project step when no project was added.
onboarding-answer-project-later = Later
# Onboarding › step bar: the answer of the Look step. $palette is the color scheme's name, $layout the sidebar layout's name.
onboarding-answer-look = { $palette }, { $layout }
# Onboarding › footer: the button that goes back a step.
onboarding-back = Back
# Onboarding › Project › footer: the button that adds the highlighted repository. $project is its folder name.
onboarding-add-named = Add { $project }
# Onboarding › Project › footer: the add button while no repository is highlighted.
onboarding-add-project = Add project
# Onboarding › Project › footer: the button that goes on without adding a project.
onboarding-not-now = Not now
# Onboarding › footer: the last button for someone new with a project. $project is the project's name.
onboarding-open-project = Open { $project }
# Onboarding › footer: the last button, which closes the setup.
onboarding-done = Done
# Onboarding › footer: after the Enter key, what it does on the last step: open the project.
onboarding-hint-open = open
# Onboarding › footer: after the Enter key, what it does on the last step: close the setup.
onboarding-hint-done = done
# Onboarding › footer: after the Enter key, what it does: go to the next step.
onboarding-hint-next = next
# Onboarding › footer: after the Esc key, what it does: go back a step.
onboarding-hint-back = back

## Welcome

# Onboarding › Welcome: the caption of the card that lists what was found on this computer.
onboarding-welcome-checking = Checking this machine
# Onboarding › Welcome › Checking this machine: the row shown while agents are looked for.
onboarding-welcome-agents = Agents
# Onboarding › Welcome › Checking this machine: the state of a row still being looked for.
onboarding-welcome-looking = Looking
# Onboarding › Welcome › Checking this machine: an agent that can start a session now.
onboarding-welcome-agent-ready = Ready
# Onboarding › Welcome › Checking this machine: an agent that Arakun installs at its first session.
onboarding-welcome-agent-first-use = Set up at its first session
# Onboarding › Welcome › Checking this machine: an agent that is not on this computer.
onboarding-welcome-agent-missing = Not installed
# Onboarding › Welcome › Checking this machine: the GitHub row while the GitHub CLI is asked. "GitHub CLI" is a product name.
onboarding-welcome-github-asking = Asking the GitHub CLI
# Onboarding › Welcome › Checking this machine: the GitHub CLI is signed in.
onboarding-welcome-github-signed-in = Signed in
# Onboarding › Welcome › Checking this machine: the GitHub CLI is not signed in.
onboarding-welcome-github-signed-out = Signed out
# Onboarding › Welcome: the button that starts the setup.
onboarding-start = Start
# Onboarding › Welcome: the text under the heading.
onboarding-welcome-intro = One window for the coding agents you already have. Four short questions, and most answers are already filled in.
# Onboarding › Welcome: after the Enter key, what it does.
onboarding-welcome-enter-hint = start, even before the check is done

## The live preview

# Onboarding › preview: the caption on the Agents step. $agent is the agent's name, like Claude Code.
onboarding-preview-agent = { $agent } starts new sessions
# Onboarding › preview: the caption on the Project step. $project is the project's name.
onboarding-preview-project = { $project }, ready for a session
# Onboarding › preview: the caption on the Project step before a project is added.
onboarding-preview-no-project = no project yet
# Onboarding › preview: the caption on the Connect step once GitHub is signed in.
onboarding-preview-github = GitHub joins the sidebar when you finish
# Onboarding › preview: the caption on the Connect step when nothing is connected.
onboarding-preview-nothing-connected = nothing connected yet
# Onboarding › preview: the heading of the small start screen. $project is the project's name.
onboarding-preview-heading-project = What should we work on in { $project }?
# Onboarding › preview: the heading of the small start screen before a project is added.
onboarding-preview-heading = What should we work on?
# Onboarding › preview: the tab in the small window.
onboarding-preview-new-session = New session
# Onboarding › preview: the line above the small window, shown in capitals. $note is one of the onboarding-preview captions.
onboarding-preview-caption = Your Arakun · { $note }

## Agents

# Onboarding › Agents: shown while the computer is searched.
onboarding-agents-looking = Looking for agents
# Onboarding › Agents: the line above the list. $found is how many can run, $total how many were looked for.
onboarding-agents-found =
    { $total ->
        [one] Checked this machine · { $found } of { $total } agent found
       *[other] Checked this machine · { $found } of { $total } agents found
    }
# Onboarding › Agents and Connect: the button that looks again.
onboarding-check-again = Check again
# Onboarding › Agents: under an agent's name, when it can start a session now.
onboarding-agent-ready = Ready to start a session
# Onboarding › Agents: under an agent's name, when Arakun installs it with npm. npm is a tool's name.
onboarding-agent-first-use = Installed with npm at the first session, after asking
# Onboarding › Agents: under an agent's name, when it is not on this computer.
onboarding-agent-missing = Not found on this machine
# Onboarding › Agents: the tag on an agent that Arakun installs at its first session.
onboarding-agent-first-use-badge = Set up at first session
# Onboarding › Agents: the caption above what else was found.
onboarding-agents-also-found = Also found
# Onboarding › Agents › Also found: GitHub is signed in. "Connect" is the name of the last step.
onboarding-agents-also-github = GitHub, signed in through the GitHub CLI. Connect has it already.
# Onboarding › Agents: the note under the list.
onboarding-agents-sign-in-note = An agent that is not signed in says how when you start a session with it.
# Onboarding › Agents: the link for Claude Code and Codex when npm is missing. Node.js and npm are names.
onboarding-install-node = Needs Node.js for npm
# Onboarding › Agents: the link to get OpenCode, an agent.
onboarding-install-opencode = Get OpenCode
# Onboarding › Agents: the link to get Droid, an agent.
onboarding-install-droid = Get Droid
# Onboarding › Agents: the link to get the Devin CLI, an agent.
onboarding-install-devin = Get the Devin CLI
# Onboarding › Agents: the link to get the Cursor CLI, an agent.
onboarding-install-cursor = Get the Cursor CLI
# Onboarding › Agents: the link to get the Antigravity CLI, an agent.
onboarding-install-antigravity = Get the Antigravity CLI

## Look

# Onboarding › Look: the switch choice for dark colors.
onboarding-look-dark = Dark
# Onboarding › Look: the switch choice for light colors.
onboarding-look-light = Light
# Onboarding › Look: the caption above the palettes.
onboarding-look-color-scheme = Color scheme
# Onboarding › Look: the caption above the sidebar layouts.
onboarding-look-sidebar = Sidebar
# Onboarding › Look: the hint beside the Sidebar caption.
onboarding-look-sidebar-hint = Arrange it piece by piece in Settings
# Onboarding › Look: the line under the "Needs you" sidebar layout.
onboarding-preset-needs-you = What needs you on top
# Onboarding › Look: the line under the "Switcher" sidebar layout.
onboarding-preset-switcher = One project at a time
# Onboarding › Look: the line under the "View strip" sidebar layout.
onboarding-preset-view-strip = Views in a strip

## Connect

# Onboarding › Connect › GitHub: the tag when the GitHub CLI is signed in.
onboarding-github-connected = Connected
# Onboarding › Connect › GitHub: the tooltip of the button that copies the sign-in command.
onboarding-github-copy-command = Copy the command
# Onboarding › Connect › GitHub: the button that opens the GitHub CLI's page.
onboarding-github-get-gh = Get the GitHub CLI
# Onboarding › Connect › GitHub: under the name when not signed in; the command follows on a button.
onboarding-github-signed-out = Signed out. Run this in a terminal:
# Onboarding › Welcome and Connect › GitHub: the GitHub CLI is not on this computer.
onboarding-github-no-gh = The GitHub CLI is not installed
# Onboarding › Connect › GitHub: under the name, what it gives.
onboarding-github-about = Reviews and checks in the sidebar, through the GitHub CLI's sign-in
# Onboarding › Connect › Phone remote: the name of the row.
onboarding-phone-title = Phone remote
# Onboarding › Connect › Phone remote: the switch that opens the Phone tab after the setup.
onboarding-phone-pair-later = Pair after setup
# Onboarding › Connect › Phone remote: the button in a setup opened again.
onboarding-phone-open-tab = Open the Phone tab
# Onboarding › Connect › Phone remote: under the name for someone with no project yet.
onboarding-phone-about-later = Follow sessions and answer agents from your phone. The Phone tab opens once you have a project.
# Onboarding › Connect › Phone remote: under the name.
onboarding-phone-about = Follow sessions and answer agents from your phone
# Onboarding › Connect: the name of the crash reports row, and what a screen reader says for its switch.
onboarding-reports-title = Crash reports and usage counts
# Onboarding › Connect › Crash reports: an environment variable turned them on. $variable is its name; keep it as it is.
onboarding-reports-forced-on = On while { $variable } is set.
# Onboarding › Connect › Crash reports: an environment variable turned them off. $variable is its name; keep it as it is.
onboarding-reports-forced-off = Off while { $variable } is set.
# Onboarding › Connect › Crash reports: crash reports and usage counts were set apart in Settings.
onboarding-reports-split = Partly on, as chosen in Settings › Privacy.
# Onboarding › Connect › Crash reports: the switch is on.
onboarding-reports-on = On. They tell us what breaks and what gets used.
# Onboarding › Connect › Crash reports: the switch is off.
onboarding-reports-off = Off until you turn them on. They tell us what breaks and what gets used.
# Onboarding › Connect: the caption above what a crash report holds.
onboarding-reports-holds = What a crash report holds
# Onboarding › Connect: the link to the page that lists what is sent.
onboarding-reports-details = What is sent
