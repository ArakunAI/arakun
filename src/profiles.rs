//! Profiles: named groups of projects, for the sidebar's Profiles layout.
//! Kept in `profiles.json` next to the state. A project is in one profile at
//! most; one in none is listed under Other projects.

use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

/// A group of projects. Its icon and color are its first project's.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Profile {
    pub id: String,
    pub name: String,
    #[serde(default)]
    pub projects: Vec<PathBuf>,
    /// What its sidebar has different from the shared one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub look: Option<crate::sidebar::Own>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Profiles {
    pub list: Vec<Profile>,
    /// The profile the sidebar shows; `None` for All projects.
    active: Option<String>,
}

impl Profiles {
    pub fn active(&self) -> Option<&Profile> {
        self.get(self.active.as_deref()?)
    }

    pub fn get(&self, id: &str) -> Option<&Profile> {
        self.list.iter().find(|p| p.id == id)
    }

    /// The profile `project` is in.
    pub fn of(&self, project: &Path) -> Option<&Profile> {
        self.list
            .iter()
            .find(|p| p.projects.iter().any(|x| x == project))
    }

    /// Shows profile `id`, or All projects.
    pub fn show(&mut self, id: Option<&str>) {
        self.active = id.filter(|id| self.get(id).is_some()).map(str::to_string);
    }

    /// Adds a profile, or changes the one with `id`. Its projects leave the
    /// profile they were in. Returns its id.
    pub fn put(&mut self, id: Option<&str>, name: &str, projects: Vec<PathBuf>) -> String {
        for p in &mut self.list {
            p.projects.retain(|x| !projects.contains(x));
        }
        if let Some(p) = id.and_then(|id| self.list.iter_mut().find(|p| p.id == id)) {
            p.name = name.to_string();
            p.projects = projects;
            return p.id.clone();
        }
        let next = self
            .list
            .iter()
            .filter_map(|p| p.id.parse::<u64>().ok())
            .max()
            .map_or(1, |n| n + 1);
        let id = next.to_string();
        self.list.push(Profile {
            id: id.clone(),
            name: name.to_string(),
            projects,
            look: None,
        });
        id
    }

    /// Gives profile `id` a sidebar of its own, or takes it. Whether that
    /// changed anything.
    pub fn set_look(&mut self, id: &str, look: Option<crate::sidebar::Own>) -> bool {
        let profile = self.list.iter_mut().find(|p| p.id == id);
        let Some(p) = profile.filter(|p| p.look != look) else {
            return false;
        };
        p.look = look;
        true
    }

    /// Moves `project` to profile `id`, or out of its profile. It takes the
    /// place of `at` when that is in the profile, else it goes last.
    pub fn move_to(&mut self, project: &Path, id: Option<&str>, at: Option<&Path>) {
        let to = id.map(|id| self.list.iter().position(|p| p.id == id));
        // A profile that is gone: the project stays where it is.
        if to == Some(None) {
            return;
        }
        let to = to.flatten();
        let place = to.and_then(|to| self.list[to].projects.iter().position(|p| Some(&**p) == at));
        for p in &mut self.list {
            p.projects.retain(|x| x != project);
        }
        if let Some(to) = to {
            let projects = &mut self.list[to].projects;
            let place = place.unwrap_or(projects.len()).min(projects.len());
            projects.insert(place, project.to_path_buf());
        }
    }

    /// Adds `projects` to the profile called `name`, or makes it.
    pub fn fill(&mut self, name: &str, projects: Vec<PathBuf>) {
        let known = self
            .list
            .iter()
            .find(|p| p.name.to_lowercase() == name.to_lowercase())
            .map(|p| p.id.clone());
        match known {
            Some(id) => {
                for p in projects {
                    self.move_to(&p, Some(&id), None);
                }
            }
            None => {
                self.put(None, name, projects);
            }
        }
    }

    /// Removes a profile. Its projects stay, in no profile.
    pub fn remove(&mut self, id: &str) {
        self.list.retain(|p| p.id != id);
        if self.active.as_deref() == Some(id) {
            self.active = None;
        }
    }

    pub fn load() -> Self {
        crate::stored::load(&file()).unwrap_or_default()
    }

    pub fn save(&self) {
        if let Ok(bytes) = crate::stored::to_bytes(self) {
            // l10n: a log line
            crate::stored::write_soon(&file(), bytes, "could not save the profiles");
        }
    }
}

/// A profile to suggest.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Group {
    pub name: String,
    pub projects: Vec<PathBuf>,
}

/// Groups projects by the owner of their GitHub repository, or by the folder
/// they are in without one. The largest first; a project alone is left out.
pub fn suggest(projects: Vec<(PathBuf, Option<String>)>) -> Vec<Group> {
    let mut groups: Vec<Group> = Vec::new();
    for (path, owner) in projects {
        let folder = || Some(path.parent()?.file_name()?.to_string_lossy().into_owned());
        let Some(name) = owner.or_else(folder) else {
            continue;
        };
        match groups
            .iter_mut()
            .find(|g| g.name.to_lowercase() == name.to_lowercase())
        {
            Some(g) => g.projects.push(path),
            None => groups.push(Group {
                name,
                projects: vec![path],
            }),
        }
    }
    groups.retain(|g| g.projects.len() > 1);
    groups.sort_by_key(|g| std::cmp::Reverse(g.projects.len()));
    groups
}

fn file() -> PathBuf {
    crate::paths::store(crate::paths::PROFILES)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn paths(names: &[&str]) -> Vec<PathBuf> {
        names.iter().map(PathBuf::from).collect()
    }

    #[test]
    fn a_project_is_in_one_profile_at_most() {
        let mut p = Profiles::default();
        let a = p.put(None, "Work", paths(&["/a", "/b"]));
        let b = p.put(None, "Home", paths(&["/b", "/c"]));
        assert_ne!(a, b);
        assert_eq!(p.get(&a).unwrap().projects, paths(&["/a"]));
        assert_eq!(p.of(Path::new("/b")).unwrap().name, "Home");
        assert!(p.of(Path::new("/d")).is_none());
    }

    #[test]
    fn editing_keeps_the_place_and_the_id() {
        let mut p = Profiles::default();
        let a = p.put(None, "Work", paths(&["/a"]));
        p.put(None, "Home", paths(&["/b"]));
        assert_eq!(p.put(Some(&a), "Client", paths(&["/a", "/b"])), a);
        assert_eq!(p.list[0].name, "Client");
        assert!(p.list[1].projects.is_empty());
    }

    #[test]
    fn a_moved_project_takes_the_place_it_is_dropped_on() {
        let mut p = Profiles::default();
        let a = p.put(None, "Work", paths(&["/a", "/b", "/c"]));
        let b = p.put(None, "Home", paths(&["/d"]));
        let at = |p: &Profiles, id: &str| p.get(id).unwrap().projects.clone();
        p.move_to(Path::new("/a"), Some(&a), Some(Path::new("/c")));
        assert_eq!(at(&p, &a), paths(&["/b", "/c", "/a"]));
        p.move_to(Path::new("/a"), Some(&a), Some(Path::new("/b")));
        assert_eq!(at(&p, &a), paths(&["/a", "/b", "/c"]));
        p.move_to(Path::new("/a"), Some(&b), None);
        assert_eq!(at(&p, &b), paths(&["/d", "/a"]));
        p.move_to(Path::new("/a"), Some("gone"), None);
        assert_eq!(at(&p, &b), paths(&["/d", "/a"]));
        p.move_to(Path::new("/a"), None, None);
        assert!(p.of(Path::new("/a")).is_none());
    }

    #[test]
    fn suggestions_follow_the_owner_then_the_folder() {
        let project = |path: &str, owner: Option<&str>| (path.into(), owner.map(str::to_string));
        let groups = suggest(vec![
            project("/code/one", Some("Northwind")),
            project("/work/notes", None),
            project("/other/two", Some("northwind")),
            project("/work/plans", None),
            project("/code/three", Some("northwind")),
            project("/code/alone", Some("harbor")),
        ]);
        let names: Vec<_> = groups.iter().map(|g| g.name.as_str()).collect();
        assert_eq!(names, ["Northwind", "work"]);
        assert_eq!(
            groups[0].projects,
            paths(&["/code/one", "/other/two", "/code/three"])
        );
    }

    #[test]
    fn filling_a_known_name_adds_to_that_profile() {
        let mut p = Profiles::default();
        p.put(None, "Work", paths(&["/a"]));
        p.fill("work", paths(&["/b"]));
        p.fill("Home", paths(&["/c"]));
        assert_eq!(p.list.len(), 2);
        assert_eq!(p.list[0].projects, paths(&["/a", "/b"]));
    }

    #[test]
    fn removing_the_one_shown_goes_back_to_all_projects() {
        let mut p = Profiles::default();
        let a = p.put(None, "Work", paths(&["/a"]));
        p.show(Some(&a));
        assert_eq!(p.active().unwrap().id, a);
        p.remove(&a);
        assert!(p.active().is_none());
        // One that is gone can't be shown.
        p.show(Some(&a));
        assert_eq!(p, Profiles::default());
    }

    #[test]
    fn a_new_profile_never_takes_an_id_in_use() {
        let mut p = Profiles::default();
        let a = p.put(None, "One", vec![]);
        let b = p.put(None, "Two", vec![]);
        p.remove(&a);
        assert_ne!(p.put(None, "Three", vec![]), b);
    }

    #[test]
    fn a_file_of_every_release_loads_in_full() {
        crate::stored::tests::every_release_as::<Profiles>("profiles.json");
    }
}
