# English source for the repository picker. Crowdin translates it into locales/<locale>/.
# Every key starts with its area and has a comment that says where it shows.
# The picker shows in the setup's Project step and when you add a project.

# Repository picker: the search field's placeholder. Keep ~/… as it is: it starts a path.
picker-search-placeholder = Zoek repositories of typ een pad (~/…)
# Repository picker: the dialog's title, and the button of the system folder dialog it opens.
picker-title = Project toevoegen
# Repository picker: the line under the dialog's title, when nothing more specific says why it opened.
picker-description = Kies een git repository. Elke branch waar je aan werkt wordt zijn eigen omgeving.
# Repository picker: the heading over the list while the search field is empty.
picker-section-recent = Recente repositories
# Repository picker: the heading over the list of repositories that match the search.
picker-section-repositories = Bewaarplaatsen
# Repository picker: next to the list's heading while it looks for repositories in the home folder.
picker-count-scanning = Scannen…
# Repository picker: next to the list's heading while it reads a folder's contents.
picker-count-reading = Lezen…
# Repository picker: next to the list's heading, how many repositories it lists.
picker-count-repositories =
    { $count ->
        [one] { $count } repository
       *[other] { $count } repository's
    }
# Repository picker: next to the list's heading while browsing a path, how many folders it lists.
picker-count-folders =
    { $count ->
        [one] { $count } map
       *[other] { $count } mappen
    }
# Repository picker: in place of the list while it looks for repositories for the first time.
picker-empty-scanning = Zoeken naar git repositories in uw thuis map…
# Repository picker: in place of the list while it reads a folder.
picker-empty-reading = Deze map wordt gelezen…
# Repository picker: in place of the list when a folder has no folders in it. $keys is the shortcut, such as Ctrl+Enter.
picker-empty-folder = Geen mappen hier. Druk op { $keys } om deze map toe te voegen.
# Repository picker: in place of the list when no repository matches the search. Keep ~/code/app as it is.
picker-empty-search = Er komen geen repositories overeen. Typ een pad zoals ~/code/app om te bladeren, of plak een URL om te klonen.
# Repository picker: at the end of a row, for a repository that is already in Arakun.
picker-row-added = Toegevoegd
# Repository picker: at the end of a row that clones a pasted URL.
picker-row-clone = Dupliceren
# Repository picker: a row that clones a pasted URL into this computer. $repo is the repository, such as owner/app.
picker-clone-here = Dupliceer { $repo}
# Repository picker: the line under the clone row, where the clone goes. $path is a folder, such as ~/code/app.
picker-clone-into = in { $path}
# Repository picker: a row that clones a pasted URL on a connected server. $repo is the repository, $server the server's name.
picker-clone-on = Dupliceer { $repo } op { $server}
# Repository picker: the line under a row that clones on a server.
picker-clone-on-detail = met de git van die machine en zijn logins
# Repository picker: a notice while a clone runs. $repo is the repository being cloned.
picker-cloning = { $repo }… blijft open totdat het toegevoegd is.
# Repository picker: a notice when the chosen folder sits inside a repository. $path is the folder, $root the repository's folder.
picker-inside-repo = { $path } is in de repository { $root}.
# Repository picker: a notice when the chosen folder is not a git repository. $path is the folder.
picker-not-repo = { $path } is nog geen git repository.
# Repository picker: a button in the notice that adds the repository around the chosen folder. $name is that repository's folder name.
picker-add-enclosing = { $name } toevoegen
# Repository picker: a button in the notice that runs git init in the chosen folder and adds it.
picker-init = Initialiseren en toevoegen
# Repository picker: an error when the chosen path is not a folder. $path is the path.
picker-error-not-folder = { $path } is geen map
# Repository picker: an error when the chosen repository is already a project. $path is its folder.
picker-error-already-added = { $path } is al in Arakun je
# Repository picker: an error when the clone's folder holds another repository. $path is the folder, $repo the repository in it.
picker-error-holds = { $path } heeft al { $repo}
# Repository picker: an error when the clone's folder is already there and is not a repository. $path is the folder.
picker-error-exists = { $path } bestaat al
# Repository picker: the label after the ↑↓ keys in the bottom bar.
picker-hint-navigate = navigate
# Repository picker: the label after the Enter key in the bottom bar, while searching.
picker-hint-add = toevoegen
# Repository picker: the label after the Enter key in the bottom bar, while browsing folders.
picker-hint-open-add = open / toevoegen
# Repository picker: the label after the Tab key in the bottom bar.
picker-hint-browse = blader
# Repository picker: a button in the bottom bar, on Windows, that opens the system's folder dialog.
picker-choose-folder = Map kiezen…
# Repository picker: a button in the bottom bar that starts browsing from the home folder.
picker-browse-home = Blader naar huis
# Repository picker: a button in the bottom bar, while browsing folders, that adds the folder shown.
picker-add-here = Deze map toevoegen
