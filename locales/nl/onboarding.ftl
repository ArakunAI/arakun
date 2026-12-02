# English source for the setup a new user walks through. Crowdin translates it into locales/<locale>/.
# Every key starts with its area and has a comment that says where it shows.


## The steps

# Onboarding › step bar: the name of the welcome step.
onboarding-step-welcome = Verwelkoming
# Onboarding › step bar: the name of the step that picks the agent for new sessions.
onboarding-step-agents = Agenten
# Onboarding › step bar: the name of the step that adds the first project.
onboarding-step-project = Project
# Onboarding › step bar: the name of the step that picks colors and the sidebar layout.
onboarding-step-look = uiterlijk
# Onboarding › step bar: the name of the step about GitHub, the phone and crash reports.
onboarding-step-connect = Verbinden
# Onboarding › footer: the button that goes on to the Agents step.
onboarding-next-agents = Volgende: agenten
# Onboarding › footer: the button that goes on to the Project step.
onboarding-next-project = Volgende: Project
# Onboarding › footer: the button that goes on to the Look step.
onboarding-next-look = Volgende: uiterlijk
# Onboarding › footer: the button that goes on to the Connect step.
onboarding-next-connect = Volgende: verbinden
# Onboarding › Welcome: the big heading under the raccoon.
onboarding-welcome-title = Welkom bij Aramees
# Onboarding › Agents: the heading of the step.
onboarding-agents-title = Welke agent start nieuwe sessies?
# Onboarding › Agents: the line under the heading.
onboarding-agents-blurb = Arakun je gebruikt de agenten die je al hebt. Je kunt later overschakelen op een andere sessie.
# Onboarding › Project: the heading of the step for someone new.
onboarding-project-title = Waar werk je?
# Onboarding › Project: the heading of the step when the setup is opened again and a project exists.
onboarding-project-title-again = Nog een project toevoegen
# Onboarding › Project: the line under the heading.
onboarding-project-blurb = Kies een git repository. Elke branch waar je aan werkt krijgt zijn eigen omgeving, met zijn eigen agenten, terminals en browser.
# Onboarding › Look: the heading of the step.
onboarding-look-title = Maak het van jou
# Onboarding › Look: the line under the heading.
onboarding-look-blurb = Het venster verandert terwijl u kiest. Corners, spatiëring en de rest zijn in Instellingen.
# Onboarding › Connect: the heading of the step.
onboarding-connect-title = Iets buiten deze machine?
# Onboarding › Connect: the line under the heading. "All three" are GitHub, the phone and crash reports.
onboarding-connect-blurb = Alle drie zijn optioneel. Elke kan wachten, en elke staat later in de instellingen.

## The bar and the footer

# Onboarding › top bar: the button that leaves the setup the first time, before it is done.
onboarding-skip = Instellingen overslaan
# Onboarding › top bar: the button that closes a setup opened again from the palette.
onboarding-close = Afsluiten
# Onboarding › top bar: the title at the left of the bar.
onboarding-bar-title = Aramees opzetten
# Onboarding › step bar: the answer of the Project step when no project was added.
onboarding-answer-project-later = Later
# Onboarding › step bar: the answer of the Look step. $palette is the color scheme's name, $layout the sidebar layout's name.
onboarding-answer-look = { $palette }, { $layout}
# Onboarding › footer: the button that goes back a step.
onboarding-back = Achterzijde
# Onboarding › Project › footer: the button that adds the highlighted repository. $project is its folder name.
onboarding-add-named = { $project } toevoegen
# Onboarding › Project › footer: the add button while no repository is highlighted.
onboarding-add-project = Project toevoegen
# Onboarding › Project › footer: the button that goes on without adding a project.
onboarding-not-now = Niet nu
# Onboarding › footer: the last button for someone new with a project. $project is the project's name.
onboarding-open-project = Open { $project}
# Onboarding › footer: the last button, which closes the setup.
onboarding-done = Voltooid
# Onboarding › footer: after the Enter key, what it does on the last step: open the project.
onboarding-hint-open = Open
# Onboarding › footer: after the Enter key, what it does on the last step: close the setup.
onboarding-hint-done = klaar
# Onboarding › footer: after the Enter key, what it does: go to the next step.
onboarding-hint-next = volgende
# Onboarding › footer: after the Esc key, what it does: go back a step.
onboarding-hint-back = achterkant

## Welcome

# Onboarding › Welcome: the caption of the card that lists what was found on this computer.
onboarding-welcome-checking = Deze machine controleren
# Onboarding › Welcome › Checking this machine: the row shown while agents are looked for.
onboarding-welcome-agents = Agenten
# Onboarding › Welcome › Checking this machine: the state of a row still being looked for.
onboarding-welcome-looking = Kijkt
# Onboarding › Welcome › Checking this machine: an agent that can start a session now.
onboarding-welcome-agent-ready = Klaar
# Onboarding › Welcome › Checking this machine: an agent that Arakun installs at its first session.
onboarding-welcome-agent-first-use = Instellen tijdens de eerste sessie
# Onboarding › Welcome › Checking this machine: an agent that is not on this computer.
onboarding-welcome-agent-missing = Niet geïnstalleerd
# Onboarding › Welcome › Checking this machine: the GitHub row while the GitHub CLI is asked. "GitHub CLI" is a product name.
onboarding-welcome-github-asking = Vragen aan de GitHub CLI
# Onboarding › Welcome › Checking this machine: the GitHub CLI is signed in.
onboarding-welcome-github-signed-in = Ingelogd
# Onboarding › Welcome › Checking this machine: the GitHub CLI is not signed in.
onboarding-welcome-github-signed-out = Uitgelogd
# Onboarding › Welcome: the button that starts the setup.
onboarding-start = Beginnen
# Onboarding › Welcome: the text under the heading.
onboarding-welcome-intro = Eén venster voor de coderingsagenten die je al hebt. Vier korte vragen en de meeste antwoorden zijn al ingevuld.
# Onboarding › Welcome: after the Enter key, what it does.
onboarding-welcome-enter-hint = start nog voordat de controle is voltooid

## The live preview

# Onboarding › preview: the caption on the Agents step. $agent is the agent's name, like Claude Code.
onboarding-preview-agent = { $agent } start nieuwe sessies
# Onboarding › preview: the caption on the Project step. $project is the project's name.
onboarding-preview-project = { $project }, klaar voor een sessie
# Onboarding › preview: the caption on the Project step before a project is added.
onboarding-preview-no-project = nog geen project
# Onboarding › preview: the caption on the Connect step once GitHub is signed in.
onboarding-preview-github = GitHub toetreedt de zijbalk als je klaar bent
# Onboarding › preview: the caption on the Connect step when nothing is connected.
onboarding-preview-nothing-connected = Nog niets verbonden
# Onboarding › preview: the heading of the small start screen. $project is the project's name.
onboarding-preview-heading-project = Waar moeten we aan werken in { $project}?
# Onboarding › preview: the heading of the small start screen before a project is added.
onboarding-preview-heading = Waar moeten we aan werken?
# Onboarding › preview: the tab in the small window.
onboarding-preview-new-session = Nieuwe sessie
# Onboarding › preview: the line above the small window, shown in capitals. $note is one of the onboarding-preview captions.
onboarding-preview-caption = Uw Arafat · { $note}

## Agents

# Onboarding › Agents: shown while the computer is searched.
onboarding-agents-looking = Zoeken naar agenten
# Onboarding › Agents: the line above the list. $found is how many can run, $total how many were looked for.
onboarding-agents-found =
    { $total ->
        [one] Heeft gecontroleerd op deze machine · { $found } of { $total } agent gevonden
       *[other] Deze machine · { $found } of { $total } agenten
     } gevonden 
     }
# Onboarding › Agents and Connect: the button that looks again.
onboarding-check-again = Controleer opnieuw
# Onboarding › Agents: under an agent's name, when it can start a session now.
onboarding-agent-ready = Klaar om een sessie te starten
# Onboarding › Agents: under an agent's name, when Arakun installs it with npm. npm is a tool's name.
onboarding-agent-first-use = Geïnstalleerd met npm tijdens de eerste sessie, na vragen
# Onboarding › Agents: under an agent's name, when it is not on this computer.
onboarding-agent-missing = Niet gevonden op deze machine
# Onboarding › Agents: the tag on an agent that Arakun installs at its first session.
onboarding-agent-first-use-badge = Instellen bij eerste sessie
# Onboarding › Agents: the caption above what else was found.
onboarding-agents-also-found = Ook gevonden
# Onboarding › Agents › Also found: GitHub is signed in. "Connect" is the name of the last step.
onboarding-agents-also-github = GitHub, aangemeld via de GitHub CLI. Connect heeft het al.
# Onboarding › Agents: the note under the list.
onboarding-agents-sign-in-note = Een agent die niet is aangemeld zegt hoe je een sessie ermee begint.
# Onboarding › Agents: the link for Claude Code and Codex when npm is missing. Node.js and npm are names.
onboarding-install-node = Node.js nodig voor npm
# Onboarding › Agents: the link to get OpenCode, an agent.
onboarding-install-opencode = OpenCode verkrijgen
# Onboarding › Agents: the link to get Droid, an agent.
onboarding-install-droid = Get Droid
# Onboarding › Agents: the link to get the Devin CLI, an agent.
onboarding-install-devin = Krijg de Devin CLI
# Onboarding › Agents: the link to get the Cursor CLI, an agent.
onboarding-install-cursor = Verkrijg de Cursor CLI
# Onboarding › Agents: the link to get the Antigravity CLI, an agent.
onboarding-install-antigravity = Krijg de Anti-gravity CLI

## Look

# Onboarding › Look: the switch choice for dark colors.
onboarding-look-dark = Donker
# Onboarding › Look: the switch choice for light colors.
onboarding-look-light = Licht
# Onboarding › Look: the caption above the palettes.
onboarding-look-color-scheme = Kleuren schema
# Onboarding › Look: the caption above the sidebar layouts.
onboarding-look-sidebar = Sidebar
# Onboarding › Look: the hint beside the Sidebar caption.
onboarding-look-sidebar-hint = Rangschik het stuk per stuk in Instellingen
# Onboarding › Look: the line under the "Needs you" sidebar layout.
onboarding-preset-needs-you = Wat heeft je bovenaan nodig
# Onboarding › Look: the line under the "Switcher" sidebar layout.
onboarding-preset-switcher = Een project per keer
# Onboarding › Look: the line under the "View strip" sidebar layout.
onboarding-preset-view-strip = Weergaven in een strip

## Connect

# Onboarding › Connect › GitHub: the tag when the GitHub CLI is signed in.
onboarding-github-connected = Verbonden
# Onboarding › Connect › GitHub: the tooltip of the button that copies the sign-in command.
onboarding-github-copy-command = Kopieer het commando
# Onboarding › Connect › GitHub: the button that opens the GitHub CLI's page.
onboarding-github-get-gh = Get the GitHub CLI
# Onboarding › Connect › GitHub: under the name when not signed in; the command follows on a button.
onboarding-github-signed-out = Uitgelogd. Voer dit uit in een terminal:
# Onboarding › Welcome and Connect › GitHub: the GitHub CLI is not on this computer.
onboarding-github-no-gh = De GitHub CLI is niet geïnstalleerd
# Onboarding › Connect › GitHub: under the name, what it gives.
onboarding-github-about = Beoordelingen en checken in de zijbalk, via de aanmelding van de GitHub CLI's
# Onboarding › Connect › Phone remote: the name of the row.
onboarding-phone-title = Telefoon afstandsbediening
# Onboarding › Connect › Phone remote: the switch that opens the Phone tab after the setup.
onboarding-phone-pair-later = Koppelen na installatie
# Onboarding › Connect › Phone remote: the button in a setup opened again.
onboarding-phone-open-tab = Tabblad Telefoon openen
# Onboarding › Connect › Phone remote: under the name for someone with no project yet.
onboarding-phone-about-later = Volg sessies en beantwoord agents vanaf uw telefoon. Het tabblad Telefoon opent zodra u een project hebt.
# Onboarding › Connect › Phone remote: under the name.
onboarding-phone-about = Volg sessies en antwoord agenten van uw telefoon
# Onboarding › Connect: the name of the crash reports row, and what a screen reader says for its switch.
onboarding-reports-title = Crashrapporten en gebruiksaantallen
# Onboarding › Connect › Crash reports: an environment variable turned them on. $variable is its name; keep it as it is.
onboarding-reports-forced-on = Aan terwijl { $variable } is ingesteld.
# Onboarding › Connect › Crash reports: an environment variable turned them off. $variable is its name; keep it as it is.
onboarding-reports-forced-off = Uit terwijl { $variable } is ingesteld.
# Onboarding › Connect › Crash reports: crash reports and usage counts were set apart in Settings.
onboarding-reports-split = Gedeeltelijk aan, zoals gekozen in Instellingen number@@4Privacy.
# Onboarding › Connect › Crash reports: the switch is on.
onboarding-reports-on = Aan. Ze vertellen ons welke pauzes er breken en wat er wordt gebruikt.
# Onboarding › Connect › Crash reports: the switch is off.
onboarding-reports-off = Tot je ze inschakelt, vertellen ze ons welke pauzes breken en wat er wordt gebruikt.
# Onboarding › Connect: the caption above what a crash report holds.
onboarding-reports-holds = Wat een crashrapport bevat
# Onboarding › Connect: the link to the page that lists what is sent.
onboarding-reports-details = Wat wordt verzonden
