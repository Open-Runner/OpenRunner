//! The owner picks the repositories of the GitHub App. A picked repository
//! gets a registration named after the machine and the repository, and a
//! registration that was opened in this way is closed when its repository is
//! picked no more. Nothing else is ever closed: a registration that somebody
//! added, a read that failed, a list that only looked shorter.

use std::cell::{Cell, RefCell};
use std::collections::VecDeque;
use std::fs;
use std::time::UNIX_EPOCH;

use openrunner_testkit::TlsMock;
use serde_json::json;
use tempfile::TempDir;
use wiremock::matchers::{header, method, path};
use wiremock::{Mock, ResponseTemplate, Times};

use super::*;
use crate::gitea_registration::tests::gitea_registration;
use crate::github_app::tests::{account, connect_account, connect_example};
use crate::password::tests::Console;
use crate::test_files::{PermissionsExt, mode, set_mode};

const MACHINE: &str = "example-host";
const REPO_A: &str = "https://github.com/example-owner/repo-a";
const REPO_B: &str = "https://github.com/example-owner/repo-b";

const FAST: Pace = Pace {
    first: Duration::ZERO,
    interval: Duration::from_hours(1),
    soon: Duration::from_secs(5),
    soon_looks: 3,
    between: Duration::from_millis(1),
    tries: 3,
};

fn urls(texts: &[&str]) -> Vec<GitHubUrl> {
    let parsed = texts.iter().map(|text| GitHubUrl::parse(text));
    parsed.collect::<Result<_, _>>().unwrap()
}

fn local(name: &str, url: &str, id: u64) -> Local {
    Local {
        name: name.to_owned(),
        known: Some((url.to_owned(), id)),
    }
}

fn mark(name: &str, url: &str, agent_id: u64) -> Mark {
    Mark {
        name: name.to_owned(),
        url: url.to_owned(),
        agent_id,
        closed: false,
    }
}

/// `mark` after its registration was closed here.
fn closed(mark: Mark) -> Mark {
    Mark {
        closed: true,
        ..mark
    }
}

/// The plan when no repository has a new name.
fn plan(machine: &str, selected: &[GitHubUrl], local: &[Local], marks: &[Mark]) -> Plan {
    super::plan(machine, selected, local, marks, &Renamed::new())
}

/// The address, the name and the number of the one on GitHub that is taken
/// over.
fn names(adds: &[Addition]) -> Vec<(&str, &str, Option<u64>)> {
    adds.iter()
        .map(|add| (add.url.as_str(), add.name.as_str(), add.replace))
        .collect()
}

#[test]
fn a_picked_repository_without_a_registration_gets_one_with_the_name_of_the_machine() {
    let plan = plan(MACHINE, &urls(&[REPO_A, REPO_B]), &[], &[]);
    // Nothing was closed here, so a registration of this name that GitHub
    // lists is the one of another machine and stays.
    let expected = [
        (REPO_A, "example-host-repo-a", None),
        (REPO_B, "example-host-repo-b", None),
    ];
    assert_eq!(names(&plan.adds), expected);
    assert_eq!((plan.closes, plan.taken), (vec![], vec![]));
}

#[test]
fn only_a_name_that_was_closed_here_for_the_same_repository_is_taken_over_on_github() {
    let ours = closed(mark("example-host-repo-a", REPO_A, 7));
    let plan_of = |local: &[Local], marks: &[Mark]| plan(MACHINE, &urls(&[REPO_A]), local, marks);

    // Only the one with the number that was closed: another machine may
    // have the name on GitHub by now.
    let plan = plan_of(&[], std::slice::from_ref(&ours));
    let taken_over = [(REPO_A, "example-host-repo-a", Some(7))];
    assert_eq!(names(&plan.adds), taken_over);
    // The mark stays until the registration is there again.
    assert_eq!((plan.kept, plan.closes), (vec![ours.clone()], vec![]));

    // A mark of another repository under this name gives no right to it.
    let other = closed(mark("example-host-repo-a", REPO_B, 7));
    let plan = plan_of(&[], &[other]);
    assert_eq!(names(&plan.adds), [(REPO_A, "example-host-repo-a", None)]);

    // Somebody added a registration under the name: it is theirs, the mark
    // goes and nothing is closed.
    let theirs = local("example-host-repo-a", REPO_B, 9);
    let plan = plan_of(&[theirs], &[ours]);
    assert_eq!((plan.kept, plan.closes), (vec![], vec![]));
    // The repository gets another name, and nothing on GitHub is taken over.
    let other_name = [(REPO_A, "example-host-example-owner-repo-a", None)];
    assert_eq!(names(&plan.adds), other_name);
}

#[test]
fn a_repository_that_has_any_registration_here_gets_no_second_one() {
    // Somebody added it under a name of their own, and GitHub wrote the
    // address in another case.
    let by_hand = local("my-own-name", "https://github.com/Example-Owner/Repo-A/", 4);
    let plan = plan(MACHINE, &urls(&[REPO_A, REPO_B]), &[by_hand], &[]);
    assert_eq!(names(&plan.adds), [(REPO_B, "example-host-repo-b", None)]);
    assert_eq!(plan.closes, []);
}

#[test]
fn only_a_registration_that_was_opened_here_is_closed_when_its_repository_is_picked_no_more() {
    let opened = mark("example-host-repo-a", REPO_A, 7);
    let locals = [
        local("example-host-repo-a", REPO_A, 7),
        local("by-hand", REPO_B, 8),
    ];
    let plan = plan(MACHINE, &[], &locals, std::slice::from_ref(&opened));
    assert_eq!(plan.closes, std::slice::from_ref(&opened));
    assert_eq!(plan.kept, [opened]);
    assert_eq!(plan.adds, []);
}

#[test]
fn a_registration_that_somebody_added_later_under_the_same_name_is_not_closed() {
    let opened = mark("example-host-repo-a", REPO_A, 7);
    for theirs in [
        // Removed and added again by hand: GitHub gave it another number.
        local("example-host-repo-a", REPO_A, 8),
        // The name leads to another repository now.
        local("example-host-repo-a", REPO_B, 7),
    ] {
        let plan = plan(MACHINE, &[], &[theirs], std::slice::from_ref(&opened));
        assert_eq!((plan.closes, plan.kept), (vec![], vec![]));
    }
    // The registration is gone: its mark goes too, and nothing is closed.
    let plan = plan(MACHINE, &[], &[], std::slice::from_ref(&opened));
    assert_eq!((plan.closes, plan.kept), (vec![], vec![]));
}

#[test]
fn a_registration_that_cannot_be_read_is_not_closed_and_stops_new_ones() {
    let opened = mark("example-host-repo-a", REPO_A, 7);
    let unread = Local {
        name: "example-host-repo-a".to_owned(),
        known: None,
    };
    let plan = plan(
        MACHINE,
        &urls(&[REPO_B]),
        &[unread],
        std::slice::from_ref(&opened),
    );
    assert_eq!(plan.closes, []);
    // It may be the registration of the picked repository.
    assert_eq!(plan.adds, []);
    assert_eq!(plan.kept, [opened]);
    assert_eq!(plan.unread, ["example-host-repo-a"]);
}

#[test]
fn a_name_that_another_registration_has_is_told_and_not_taken() {
    let theirs = [
        local("Example-Host-Repo-A", REPO_B, 3),
        local("example-host-example-owner-repo-a", REPO_B, 4),
    ];
    let plan = plan(MACHINE, &urls(&[REPO_A]), &theirs, &[]);
    assert_eq!(plan.adds, []);
    assert_eq!(plan.taken, ["example-host-repo-a"]);
}

/// Two accounts often have a repository of the same name.
#[test]
fn the_name_of_the_account_tells_two_repositories_of_one_name_apart() {
    const OTHER: &str = "https://github.com/example-org/repo-a";
    let both = urls(&[REPO_A, OTHER]);
    let first = plan(MACHINE, &both, &[], &[]);
    let expected = [
        (REPO_A, "example-host-repo-a", None),
        (OTHER, "example-host-example-org-repo-a", None),
    ];
    assert_eq!(names(&first.adds), expected);

    // One that was closed comes back under its own name.
    let was = closed(mark("example-host-example-org-repo-a", OTHER, 9));
    let again = plan(MACHINE, &urls(&[OTHER]), &[], &[was]);
    let expected = [(OTHER, "example-host-example-org-repo-a", Some(9))];
    assert_eq!(names(&again.adds), expected);
}

#[test]
fn a_name_holds_only_the_characters_of_a_registration_name() {
    assert_eq!(
        name_for("example-host", "repo.a_1"),
        "example-host-repo.a_1"
    );
    assert_eq!(name_for("my host/..", "a b"), "my-host-..-a-b");
    assert_eq!(name_for(".hidden", "repo"), "-hidden-repo");
    for (machine, repo) in [("../..", ".."), ("a\nb", "c\u{0}d"), ("é", "ş")] {
        let name = name_for(machine, repo);
        crate::registrations::check_name(&name).unwrap();
        assert!(!name.starts_with('.') && !name.contains('/'), "{name}");
    }
}

/// The process can end after an operation and before the look that started
/// it has its mark. The next one finds what the operation left.
#[test]
fn a_change_that_no_look_saw_to_its_end_is_still_one_of_this_server() {
    const NAME: &str = "example-host-repo-a";
    let opening = mark(NAME, REPO_A, 0);
    let was = closed(mark(NAME, REPO_A, 7));
    let plan_of = |local: &[Local], marks: &[Mark]| plan(MACHINE, &[], local, marks);

    // It was opened, with a new number or with the one that it took over.
    for number in [7, 8] {
        let plan = plan_of(
            &[local(NAME, REPO_A, number)],
            &[was.clone(), opening.clone()],
        );
        let opened = [mark(NAME, REPO_A, number)];
        assert_eq!(
            (&plan.kept[..], &plan.closes[..]),
            (&opened[..], &opened[..])
        );
    }
    // It was not opened, and the number of the closed one still counts.
    let plan = plan_of(&[], &[was.clone(), opening.clone()]);
    assert_eq!((plan.kept, plan.closes), (vec![was.clone()], vec![]));
    // Its name leads to another repository, so somebody else added it.
    let plan = plan_of(&[local(NAME, REPO_B, 8)], std::slice::from_ref(&opening));
    assert_eq!((plan.kept, plan.closes), (vec![], vec![]));
    // It cannot be read now.
    let unread = Local {
        name: NAME.to_owned(),
        known: None,
    };
    let plan = plan_of(&[unread], std::slice::from_ref(&opening));
    assert_eq!((plan.kept, plan.closes), (vec![opening], vec![]));

    // The close did not come to its end.
    let plan = plan_of(&[local(NAME, REPO_A, 7)], &[was]);
    let opened = vec![mark(NAME, REPO_A, 7)];
    assert_eq!((plan.kept, plan.closes), (opened.clone(), opened));
}

fn marks_in(dir: &TempDir, text: &str) -> Marks {
    let marks = Marks::new(dir.path().join("marks"));
    fs::write(&marks.path, text).unwrap();
    fs::set_permissions(&marks.path, fs::Permissions::from_mode(0o600)).unwrap();
    marks
}

#[test]
fn the_marks_come_back_as_they_were_written() {
    let dir = TempDir::new().unwrap();
    let marks = Marks::new(dir.path().join("marks"));
    assert_eq!(marks.read().unwrap(), []);
    let written = [mark("example-host-repo-a", REPO_A, 7)];
    marks.write(&written).unwrap();
    assert_eq!(marks.read().unwrap(), written);
    assert_eq!(mode(&marks.path), 0o600);
}

/// A file with more marks than are read would stop every later look.
#[test]
fn the_oldest_closed_marks_go_when_the_file_is_full() {
    let dir = TempDir::new().unwrap();
    let marks = Marks::new(dir.path().join("marks"));
    let old = closed(mark("old", REPO_A, 1));
    let new = closed(mark("new", REPO_B, 2));
    let open = (0..999).map(|number| mark(&format!("open-{number}"), REPO_A, number));
    let mut written = vec![old];
    written.extend(open);
    written.push(new);
    marks.write(&written).unwrap();
    assert_eq!(marks.read().unwrap(), written[1..]);
}

#[test]
fn a_file_of_marks_that_is_not_one_is_refused() {
    let many = serde_json::to_string(&vec![mark("a", REPO_A, 1); 1001]).unwrap();
    let unknown = format!("[{{\"name\":\"a\",\"url\":\"{REPO_A}\",\"agent_id\":1,\"more\":1}}]");
    let negative = format!("[{{\"name\":\"a\",\"url\":\"{REPO_A}\",\"agent_id\":-1}}]");
    for text in [
        "",
        "{",
        "{}",
        "[1]",
        "[{\"name\":\"a\"}]",
        &unknown,
        &negative,
        &many,
    ] {
        let dir = TempDir::new().unwrap();
        let marks = marks_in(&dir, text);
        marks.read().unwrap_err();
        assert_eq!(fs::read_to_string(&marks.path).unwrap(), text);
    }
}

#[test]
fn a_file_of_marks_over_the_size_that_is_read_is_refused() {
    // Text that holds no mark, so only its size can refuse it.
    let text = format!("[{}]", " ".repeat(512 * 1024));
    let dir = TempDir::new().unwrap();
    let marks = marks_in(&dir, &text);
    marks.read().unwrap_err();
    assert_eq!(fs::read_to_string(&marks.path).unwrap(), text);
    // The same text within the size is the file of no mark.
    let marks = marks_in(&dir, "[  ]");
    assert_eq!(marks.read().unwrap(), []);
}

#[test]
fn a_file_of_marks_that_another_account_can_read_is_refused() {
    let dir = TempDir::new().unwrap();
    let marks = marks_in(&dir, "[]");
    set_mode(&marks.path, 0o644);
    marks.read().unwrap_err();
}

/// What GitHub answers to a read, in order; the last answer stays.
type Reads = RefCell<VecDeque<Result<Option<Vec<&'static str>>, String>>>;

/// GitHub and the operations of a machine with the registrations of `store`.
struct Fake {
    store: Registrations,
    reads: Reads,
    /// What GitHub tells about the present address; nothing without one.
    names: RefCell<BTreeMap<&'static str, Result<&'static str, String>>>,
    name_count: Cell<usize>,
    read_count: Cell<usize>,
    /// Whether the owner has installed the App nowhere.
    is_nowhere: Cell<bool>,
    /// The name of the machine that the center gives.
    machine: Cell<Option<&'static str>>,
    /// The number that GitHub gives the next registration.
    next_id: Cell<u64>,
    /// How many starts find another operation running.
    busy: Cell<u32>,
    /// Why a registration cannot be added.
    refusal: RefCell<Option<&'static str>>,
    added: RefCell<Vec<String>>,
    /// The additions that took over the registration that GitHub lists.
    replaced: RefCell<Vec<String>>,
    closed: RefCell<Vec<String>>,
    /// Whether nobody tells how an operation ended.
    is_cut: Cell<bool>,
    untold: RefCell<Vec<oneshot::Sender<Outcome>>>,
    /// A file that can be written no more once a registration was added.
    blocked: RefCell<Option<PathBuf>>,
}

impl Fake {
    fn new(data: &Path, reads: &[Result<Option<Vec<&'static str>>, String>]) -> Self {
        Self {
            store: Registrations::new(data),
            reads: RefCell::new(reads.iter().cloned().collect()),
            names: RefCell::default(),
            name_count: Cell::new(0),
            read_count: Cell::new(0),
            is_nowhere: Cell::new(false),
            machine: Cell::new(None),
            next_id: Cell::new(40),
            busy: Cell::new(0),
            refusal: RefCell::new(None),
            added: RefCell::default(),
            replaced: RefCell::default(),
            closed: RefCell::default(),
            is_cut: Cell::new(false),
            untold: RefCell::default(),
            blocked: RefCell::default(),
        }
    }

    /// Writes the files of the registration `name` of `url`.
    fn register(&self, name: &str, url: &str, id: u64) {
        let dir = self.store.dir(name);
        fs::create_dir_all(&dir).unwrap();
        let text = format!(
            "{{\"agentId\": {id}, \"agentName\": \"{name}\", \"poolId\": 1, \"gitHubUrl\": \
             \"{url}\", \"serverUrl\": \"https://pipelines.actions.githubusercontent.com/t/\"}}"
        );
        let path = dir.join(".runner");
        fs::write(&path, text).unwrap();
        fs::set_permissions(&path, fs::Permissions::from_mode(0o600)).unwrap();
    }

    fn is_busy(&self) -> bool {
        let left = self.busy.get();
        self.busy.set(left.saturating_sub(1));
        left > 0
    }

    fn done(&self) -> oneshot::Receiver<Outcome> {
        if !self.is_cut.get() {
            return Fake::ended(State::Done, None);
        }
        let (reply, ended) = oneshot::channel();
        self.untold.borrow_mut().push(reply);
        ended
    }

    fn ended(state: State, failure: Option<&str>) -> oneshot::Receiver<Outcome> {
        let (reply, ended) = oneshot::channel();
        let outcome = Outcome {
            state,
            code: failure.map(|_| "taken_on_github"),
            failure: failure.map(str::to_owned),
        };
        reply.send(outcome).unwrap();
        ended
    }
}

impl Work for &Fake {
    async fn read(&self) -> Result<Option<Selection>, String> {
        tokio::task::yield_now().await;
        self.read_count.set(self.read_count.get() + 1);
        if self.is_nowhere.get() {
            return Ok(Some(Selection {
                is_installed: false,
                repositories: Vec::new(),
                machine: None,
            }));
        }
        let mut reads = self.reads.borrow_mut();
        let read = if reads.len() > 1 {
            reads.pop_front().unwrap()
        } else {
            reads.front().unwrap().clone()
        };
        Ok(read?.map(|repositories| Selection {
            is_installed: true,
            repositories: urls(&repositories),
            machine: self.machine.get().map(str::to_owned),
        }))
    }

    async fn token(&self, url: &GitHubUrl) -> Result<Secret, String> {
        tokio::task::yield_now().await;
        Ok(Secret::new(format!("token-for-{}", url.as_str())))
    }

    async fn present(&self, url: &GitHubUrl) -> Result<Option<GitHubUrl>, String> {
        tokio::task::yield_now().await;
        self.name_count.set(self.name_count.get() + 1);
        let name = self.names.borrow().get(url.as_str()).cloned().transpose()?;
        Ok(name.map(|name| GitHubUrl::parse(name).unwrap()))
    }

    fn add(
        &self,
        addition: &Addition,
        token: Secret,
    ) -> Result<oneshot::Receiver<Outcome>, OperationError> {
        if self.is_busy() {
            return Err(OperationError::Busy);
        }
        let Addition { url, name, replace } = addition;
        assert_eq!(token.expose(), format!("token-for-{}", url.as_str()));
        self.added.borrow_mut().push(name.clone());
        if let Some(number) = replace {
            self.replaced.borrow_mut().push(format!("{name} {number}"));
        }
        if let Some(refusal) = *self.refusal.borrow() {
            return Ok(Fake::ended(State::Failed, Some(refusal)));
        }
        self.register(name, url.as_str(), self.next_id.get());
        self.next_id.set(self.next_id.get() + 1);
        if let Some(path) = &*self.blocked.borrow() {
            fs::remove_file(path).unwrap();
            fs::create_dir(path).unwrap();
        }
        Ok(self.done())
    }

    fn close(&self, name: &str) -> Result<oneshot::Receiver<Outcome>, OperationError> {
        if self.is_busy() {
            return Err(OperationError::Busy);
        }
        self.closed.borrow_mut().push(name.to_owned());
        // Only the files of the registration go; a directory that holds
        // another file stays.
        let dir = self.store.dir(name);
        fs::remove_file(dir.join(".runner")).unwrap();
        if fs::read_dir(&dir).unwrap().next().is_none() {
            fs::remove_dir(&dir).unwrap();
        }
        Ok(self.done())
    }
}

/// A machine whose GitHub App may see what `reads` tell.
struct Machine {
    root: TempDir,
    fake: Fake,
    log: Rc<RefCell<Console>>,
    turn: watch::Sender<bool>,
    seen: Seen,
    asked: Rc<Notify>,
}

impl Machine {
    fn new(reads: &[Result<Option<Vec<&'static str>>, String>]) -> Self {
        let root = TempDir::new().unwrap();
        let fake = Fake::new(root.path(), reads);
        Self {
            root,
            fake,
            log: Rc::default(),
            turn: watch::Sender::new(true),
            seen: Seen::default(),
            asked: Rc::default(),
        }
    }

    fn marks(&self) -> Marks {
        Marks::new(self.root.path().join("github-app-registrations.json"))
    }

    fn sync(&self) -> AppSync<&Fake> {
        let sides = Sides::new(
            Apps::new(self.root.path()),
            Marks::of_center(self.root.path()),
        );
        AppSync {
            sides: Rc::new(sides),
            work: &self.fake,
            chooser: Chooser::Own,
            store: self.fake.store.clone(),
            marks: self.marks(),
            machine: MACHINE.to_owned(),
            is_on: self.turn.subscribe(),
            seen: Rc::clone(&self.seen),
            asked: Rc::clone(&self.asked),
            clock: || UNIX_EPOCH + Duration::from_secs(1_700_000_000),
            told: BTreeSet::new(),
        }
    }

    /// One look of a new process.
    async fn look(&self) -> Option<LastRead> {
        self.look_of(&mut self.sync()).await
    }

    /// A look that the end of the process cuts while it waits.
    async fn cut_look(&self) {
        let limit = Duration::from_secs(1);
        tokio::time::timeout(limit, self.look()).await.unwrap_err();
    }

    async fn look_of(&self, sync: &mut AppSync<&Fake>) -> Option<LastRead> {
        sync.look(FAST, &self.log).await.unwrap()
    }

    fn registrations(&self) -> Vec<String> {
        self.fake.store.names().unwrap()
    }

    fn warnings(&self) -> Vec<String> {
        self.log.borrow().errors.clone()
    }
}

#[tokio::test(flavor = "current_thread", start_paused = true)]
async fn a_look_opens_the_registration_of_each_picked_repository_once() {
    let machine = Machine::new(&[Ok(Some(vec![REPO_A, REPO_B]))]);
    machine.fake.register("by-hand", REPO_B, 5);
    let read = machine.look().await.unwrap();
    assert_eq!((read.repositories, read.failure), (Some(2), None));
    assert_eq!(read.at, "2023-11-14T22:13:20.000Z");
    assert_eq!(*machine.fake.added.borrow(), ["example-host-repo-a"]);
    assert_eq!(
        machine.marks().read().unwrap(),
        [mark("example-host-repo-a", REPO_A, 40)]
    );
    let line = "The registration example-host-repo-a was added, because the GitHub App may see \
                its repository.\n";
    assert_eq!(machine.log.borrow().output(), line);

    machine.look().await.unwrap();
    assert_eq!(machine.fake.added.borrow().len(), 1);
    assert_eq!(machine.registrations(), ["by-hand", "example-host-repo-a"]);
    assert_eq!(machine.warnings(), [] as [String; 0]);
}

/// Two members of a center can have the same name of their own.
#[tokio::test(flavor = "current_thread", start_paused = true)]
async fn a_member_names_its_registrations_after_its_name_at_the_center() {
    let machine = Machine::new(&[Ok(Some(vec![REPO_A]))]);
    machine.fake.machine.set(Some("build-1"));
    let mut sync = machine.sync();
    sync.chooser = Chooser::Center;
    machine.look_of(&mut sync).await.unwrap();
    assert_eq!(machine.registrations(), ["build-1-repo-a"]);
    let line = "The registration build-1-repo-a was added, because the center gives its \
                repository to this server.";
    let written = machine.log.borrow().output().to_owned();
    assert!(written.contains(line), "{written}");
}

#[tokio::test(flavor = "current_thread", start_paused = true)]
async fn a_repository_that_is_picked_no_more_loses_only_the_registration_opened_for_it() {
    let machine = Machine::new(&[Ok(Some(vec![REPO_A])), Ok(Some(vec![]))]);
    machine.fake.register("by-hand", REPO_B, 5);
    machine.look().await.unwrap();
    assert_eq!(machine.registrations(), ["by-hand", "example-host-repo-a"]);

    let read = machine.look().await.unwrap();
    assert_eq!(read.repositories, Some(0));
    assert_eq!(*machine.fake.closed.borrow(), ["example-host-repo-a"]);
    assert_eq!(machine.registrations(), ["by-hand"]);
    // The mark tells later that the name on GitHub is the one of this
    // machine.
    assert_eq!(
        machine.marks().read().unwrap(),
        [closed(mark("example-host-repo-a", REPO_A, 40))]
    );
    assert_eq!(*machine.fake.replaced.borrow(), [] as [&str; 0]);
    assert!(
        machine.log.borrow().output().contains(
            "The registration example-host-repo-a was closed, because the GitHub App may see \
             its repository no more. GitHub still lists it as offline.\n"
        ),
        "{}",
        machine.log.borrow().output()
    );

    // Picked again, it comes back under the same name.
    machine
        .fake
        .reads
        .borrow_mut()
        .push_back(Ok(Some(vec![REPO_A])));
    machine.fake.reads.borrow_mut().pop_front();
    machine.look().await.unwrap();
    assert_eq!(machine.registrations(), ["by-hand", "example-host-repo-a"]);
    // With the number that the closed registration had.
    assert_eq!(*machine.fake.replaced.borrow(), ["example-host-repo-a 40"]);
    assert_eq!(
        machine.marks().read().unwrap(),
        [mark("example-host-repo-a", REPO_A, 41)]
    );
}

/// The files of a registration go when it is closed, and a directory that
/// holds something else stays. It is a registration that cannot be read
/// then, so the log must tell why no repository gets a registration.
#[tokio::test(flavor = "current_thread", start_paused = true)]
async fn a_closed_registration_whose_directory_stays_is_told_and_stops_new_ones() {
    let machine = Machine::new(&[
        Ok(Some(vec![REPO_A])),
        Ok(Some(vec![])),
        Ok(Some(vec![])),
        Ok(Some(vec![REPO_A, REPO_B])),
    ]);
    machine.look().await.unwrap();
    let dir = machine.fake.store.dir("example-host-repo-a");
    fs::write(dir.join("notes.txt"), "kept").unwrap();

    let mut sync = machine.sync();
    for _ in 0..3 {
        machine.look_of(&mut sync).await.unwrap();
    }
    assert_eq!(*machine.fake.closed.borrow(), ["example-host-repo-a"]);
    assert_eq!(fs::read_to_string(dir.join("notes.txt")).unwrap(), "kept");
    // Nothing gives this machine the name on GitHub again.
    assert_eq!(machine.marks().read().unwrap(), []);
    assert_eq!(machine.fake.added.borrow().len(), 1);
    let lines = [
        "The registration example-host-repo-a was closed, but its directory holds other files \
         and stays.",
        "No registration is added for the GitHub App while the registration example-host-repo-a \
         cannot be read.",
    ];
    assert_eq!(machine.warnings(), lines);
}

/// A registration on a Gitea server is no repository of the App: it stops no
/// new registration and is never closed, even with the name of one that the
/// App opened.
#[tokio::test(flavor = "current_thread", start_paused = true)]
async fn a_registration_on_gitea_is_left_alone() {
    let machine = Machine::new(&[Ok(Some(vec![REPO_A]))]);
    let name = "example-host-repo-b";
    let staging = machine.fake.store.prepare(name, false).unwrap();
    let dir = staging.commit_gitea(&gitea_registration()).unwrap();
    machine.marks().write(&[mark(name, REPO_B, 7)]).unwrap();
    machine.look().await.unwrap();
    assert_eq!(*machine.fake.added.borrow(), ["example-host-repo-a"]);
    assert_eq!(*machine.fake.closed.borrow(), Vec::<String>::new());
    assert!(dir.join(".gitea").exists());
    assert_eq!(machine.warnings(), Vec::<String>::new());
}

#[tokio::test(flavor = "current_thread", start_paused = true)]
async fn a_repository_that_only_one_read_misses_keeps_its_registration() {
    for second in [Ok(Some(vec![REPO_A])), Err("502".to_owned()), Ok(None)] {
        let machine = Machine::new(&[Ok(Some(vec![REPO_A])), Ok(Some(vec![])), second]);
        machine.look().await.unwrap();
        let before = machine.fake.read_count.get();
        machine.look().await;
        // The repository was asked for a second time before any close.
        assert_eq!(machine.fake.read_count.get(), before + 2);
        assert_eq!(*machine.fake.closed.borrow(), [] as [&str; 0]);
        assert_eq!(machine.registrations(), ["example-host-repo-a"]);
        assert_eq!(machine.marks().read().unwrap().len(), 1);
    }
}

#[tokio::test(flavor = "current_thread", start_paused = true)]
async fn a_read_that_fails_changes_nothing_and_is_written_once() {
    let failed = Err("GitHub answered 401".to_owned());
    let machine = Machine::new(&[Ok(Some(vec![REPO_A])), failed, Ok(Some(vec![REPO_A]))]);
    machine.look().await.unwrap();
    machine.fake.reads.borrow_mut().pop_back();

    let mut sync = machine.sync();
    for _ in 0..3 {
        let read = machine.look_of(&mut sync).await.unwrap();
        assert_eq!(read.repositories, None);
        assert_eq!(read.failure.as_deref(), Some("GitHub answered 401"));
    }
    assert_eq!(*machine.fake.closed.borrow(), [] as [&str; 0]);
    assert_eq!(machine.registrations(), ["example-host-repo-a"]);
    assert_eq!(machine.marks().read().unwrap().len(), 1);
    let line = "The repositories of the GitHub App were not read: GitHub answered 401";
    assert_eq!(machine.warnings(), [line]);

    // Another cause is news.
    let other = Err("GitHub answered 502".to_owned());
    machine.fake.reads.borrow_mut().push_back(other);
    machine.fake.reads.borrow_mut().pop_front();
    machine.look_of(&mut sync).await.unwrap();
    let second = "The repositories of the GitHub App were not read: GitHub answered 502";
    assert_eq!(machine.warnings(), [line, second]);
}

#[tokio::test(flavor = "current_thread", start_paused = true)]
async fn broken_marks_stop_the_look_before_any_change() {
    let machine = Machine::new(&[Ok(Some(vec![REPO_A]))]);
    machine.fake.register("example-host-repo-b", REPO_B, 5);
    let path = machine.root.path().join("github-app-registrations.json");
    fs::write(&path, "{").unwrap();
    fs::set_permissions(&path, fs::Permissions::from_mode(0o600)).unwrap();
    let read = machine.look().await.unwrap();
    assert!(read.failure.is_some(), "{read:?}");
    assert_eq!(*machine.fake.added.borrow(), [] as [&str; 0]);
    assert_eq!(*machine.fake.closed.borrow(), [] as [&str; 0]);
    assert_eq!(fs::read_to_string(&path).unwrap(), "{");
}

#[tokio::test(flavor = "current_thread", start_paused = true)]
async fn a_server_without_an_app_does_nothing_and_shows_no_read() {
    let machine = Machine::new(&[Ok(None)]);
    machine.fake.register("example-host-repo-a", REPO_A, 5);
    machine.seen.replace(Some(LastRead {
        at: "then".to_owned(),
        repositories: Some(1),
        failure: None,
    }));
    assert_eq!(machine.look().await, None);
    assert_eq!(*machine.seen.borrow(), None);
    assert_eq!(machine.registrations(), ["example-host-repo-a"]);
    assert_eq!(machine.warnings(), [] as [String; 0]);
}

#[tokio::test(flavor = "current_thread", start_paused = true)]
async fn a_registration_that_github_refuses_is_told_once_and_gets_no_mark() {
    let machine = Machine::new(&[Ok(Some(vec![REPO_A]))]);
    machine.fake.refusal.replace(Some("the token\nwas refused"));
    let mut sync = machine.sync();
    for _ in 0..2 {
        let read = machine.look_of(&mut sync).await.unwrap();
        // The repositories were read; one of them has no registration yet.
        assert_eq!((read.repositories, read.failure), (Some(1), None));
    }
    assert_eq!(machine.fake.added.borrow().len(), 2);
    assert_eq!(machine.marks().read().unwrap(), []);
    // A line break of the failure must not start a line of its own.
    let line = "The registration example-host-repo-a for the GitHub App was not added: the \
                token\\nwas refused";
    assert_eq!(machine.warnings(), [line]);
}

/// The registration takes jobs, so the admin must find it in the log.
#[tokio::test(flavor = "current_thread", start_paused = true)]
async fn a_mark_that_is_not_written_does_not_hide_the_new_registration() {
    let machine = Machine::new(&[Ok(Some(vec![REPO_A]))]);
    let path = machine.root.path().join("github-app-registrations.json");
    machine.fake.blocked.replace(Some(path));
    machine.look().await.unwrap();
    assert_eq!(machine.registrations(), ["example-host-repo-a"]);
    let warnings = machine.warnings();
    assert_eq!(warnings.len(), 1, "{warnings:?}");
    let added = "The registration example-host-repo-a for the GitHub App was added, but";
    assert!(warnings[0].starts_with(added), "{warnings:?}");
}

/// The worker carries an operation out after the look that waits for it was
/// dropped. What it did belongs to this server all the same.
#[tokio::test(flavor = "current_thread", start_paused = true)]
async fn a_look_that_is_cut_leaves_no_registration_that_nobody_closes() {
    let machine = Machine::new(&[Ok(Some(vec![REPO_A])), Ok(Some(vec![]))]);
    machine.fake.is_cut.set(true);
    machine.cut_look().await;
    assert_eq!(machine.registrations(), ["example-host-repo-a"]);

    // The next process, whose repository was taken out of the choice.
    machine.cut_look().await;
    assert_eq!(machine.registrations(), [] as [&str; 0]);

    // Chosen again, it takes its row on GitHub over.
    machine.fake.is_cut.set(false);
    machine.fake.reads.replace([Ok(Some(vec![REPO_A]))].into());
    machine.look().await.unwrap();
    assert_eq!(*machine.fake.replaced.borrow(), ["example-host-repo-a 40"]);
    let opened = [mark("example-host-repo-a", REPO_A, 41)];
    assert_eq!(machine.marks().read().unwrap(), opened);
    assert_eq!(machine.warnings(), [] as [String; 0]);
}

/// Without its mark nothing would ever close the registration.
#[tokio::test(flavor = "current_thread", start_paused = true)]
async fn nothing_changes_while_the_marks_cannot_be_written() {
    let machine = Machine::new(&[Ok(Some(vec![REPO_A]))]);
    let mut sync = machine.sync();
    sync.marks = Marks::new(machine.root.path().join("missing/marks"));
    machine.look_of(&mut sync).await.unwrap();
    assert_eq!(*machine.fake.added.borrow(), [] as [&str; 0]);

    let opened = mark("example-host-repo-a", REPO_A, 7);
    machine.fake.register(&opened.name, REPO_A, 7);
    let mut kept = vec![opened.clone()];
    let closing = sync.close(&opened, &mut kept, FAST, &machine.log);
    closing.await.unwrap();
    assert_eq!(*machine.fake.closed.borrow(), [] as [&str; 0]);
    assert_eq!(kept, [opened]);
    assert_eq!(machine.warnings().len(), 2, "{:?}", machine.warnings());
}

#[tokio::test(flavor = "current_thread", start_paused = true)]
async fn an_operation_of_the_admin_is_waited_for_and_not_cut() {
    let machine = Machine::new(&[Ok(Some(vec![REPO_A]))]);
    machine.fake.busy.set(2);
    machine.look().await.unwrap();
    assert_eq!(machine.registrations(), ["example-host-repo-a"]);

    // An operation that does not end in the time of a look: the next look
    // tries again.
    let machine = Machine::new(&[Ok(Some(vec![REPO_A]))]);
    machine.fake.busy.set(3);
    let read = machine.look().await.unwrap();
    assert_eq!(read.failure, None);
    assert_eq!(machine.registrations(), [] as [&str; 0]);
    assert_eq!(machine.warnings(), [] as [String; 0]);
    machine.look().await.unwrap();
    assert_eq!(machine.registrations(), ["example-host-repo-a"]);
}

/// Closes two registrations while an operation of the admin runs, during
/// which `meanwhile` comes. Returns what was closed.
async fn closed_after(meanwhile: impl FnOnce(&Machine)) -> Vec<String> {
    let machine = Machine::new(&[Ok(Some(vec![REPO_A, REPO_B])), Ok(Some(vec![]))]);
    machine.look().await.unwrap();
    machine.fake.busy.set(1);
    let change = async {
        while machine.fake.busy.get() > 0 {
            tokio::time::sleep(Duration::from_micros(100)).await;
        }
        meanwhile(&machine);
    };
    tokio::join!(machine.look(), change);
    assert_eq!(machine.warnings(), [] as [String; 0]);
    machine.fake.closed.take()
}

/// The owner turns it off to stop the closing.
#[tokio::test(flavor = "current_thread", start_paused = true)]
async fn nothing_more_is_closed_once_the_setting_is_off() {
    let (a, b) = ("example-host-repo-a", "example-host-repo-b");
    assert_eq!(closed_after(|_| {}).await, [a, b]);
    let off = |machine: &Machine| {
        machine.turn.send_replace(false);
    };
    assert_eq!(closed_after(off).await, [] as [&str; 0]);
}

#[tokio::test(flavor = "current_thread", start_paused = true)]
async fn a_registration_that_took_the_place_of_an_opened_one_stays() {
    let replaced = |machine: &Machine| {
        machine.fake.register("example-host-repo-a", REPO_A, 99);
    };
    assert_eq!(closed_after(replaced).await, ["example-host-repo-b"]);
}

#[tokio::test(flavor = "current_thread", start_paused = true)]
async fn nothing_is_read_while_the_setting_is_off_and_a_look_comes_when_it_is_turned_on() {
    let machine = Machine::new(&[Ok(Some(vec![REPO_A]))]);
    machine.turn.send_replace(false);
    let following = machine.sync().follow(FAST, &machine.log);
    let turning = async {
        tokio::time::sleep(Duration::from_hours(3)).await;
        assert_eq!(machine.fake.read_count.get(), 0);
        machine.turn.send_replace(true);
        tokio::time::sleep(Duration::from_secs(1)).await;
        assert_eq!(machine.registrations(), ["example-host-repo-a"]);
        assert_eq!(
            machine.seen.borrow().as_ref().unwrap().repositories,
            Some(1)
        );
        let reads = machine.fake.read_count.get();
        machine.turn.send_replace(false);
        tokio::time::sleep(Duration::from_hours(3)).await;
        assert_eq!(machine.fake.read_count.get(), reads);
    };
    tokio::select! {
        ended = following => panic!("the following ended: {ended:?}"),
        () = turning => {}
    }
}

/// Runs `owner` while the looks of `machine` follow each other.
async fn while_following(machine: &Machine, owner: impl Future<Output = ()>) {
    tokio::select! {
        ended = machine.sync().follow(FAST, &machine.log) => {
            panic!("the following ended: {ended:?}")
        }
        () = owner => {}
    }
}

/// The owner connects the App and chooses its repositories in one go, so
/// the registrations must not wait for the usual look.
#[tokio::test(flavor = "current_thread", start_paused = true)]
async fn a_new_app_gets_its_registrations_seconds_after_the_choice() {
    let machine = Machine::new(&[Ok(None), Ok(Some(vec![REPO_A]))]);
    while_following(&machine, async {
        tokio::time::sleep(Duration::from_secs(1)).await;
        assert_eq!(*machine.seen.borrow(), None);
        machine.fake.is_nowhere.set(true);
        tokio::time::sleep(Duration::from_secs(6)).await;
        let seen = machine.seen.borrow().clone().unwrap();
        assert_eq!((seen.repositories, seen.failure), (None, None));
        assert_eq!(machine.registrations(), [] as [&str; 0]);
        machine.fake.is_nowhere.set(false);
        tokio::time::sleep(Duration::from_secs(12)).await;
        assert_eq!(machine.registrations(), ["example-host-repo-a"]);
    })
    .await;
}

/// GitHub must not be asked every few seconds for an App that its owner
/// never installs.
#[tokio::test(flavor = "current_thread", start_paused = true)]
async fn an_app_that_stays_uninstalled_is_soon_read_at_the_usual_pace() {
    let machine = Machine::new(&[Ok(None)]);
    machine.fake.is_nowhere.set(true);
    while_following(&machine, async {
        tokio::time::sleep(Duration::from_mins(50)).await;
        // The first look and the three that may follow so soon.
        assert_eq!(machine.fake.read_count.get(), 4);
    })
    .await;
}

#[tokio::test(flavor = "current_thread", start_paused = true)]
async fn a_look_that_is_asked_for_comes_at_once_and_many_requests_do_not_pile_up() {
    let machine = Machine::new(&[Ok(Some(vec![REPO_A])), Ok(Some(vec![REPO_A, REPO_B]))]);
    while_following(&machine, async {
        tokio::time::sleep(Duration::from_secs(1)).await;
        assert_eq!(machine.fake.read_count.get(), 1);
        for _ in 0..50 {
            machine.asked.notify_one();
        }
        tokio::time::sleep(Duration::from_secs(1)).await;
        assert_eq!(machine.fake.read_count.get(), 2);
        assert_eq!(
            machine.registrations(),
            ["example-host-repo-a", "example-host-repo-b"]
        );

        // The setting stays the choice of the admin.
        machine.turn.send_replace(false);
        machine.asked.notify_one();
        tokio::time::sleep(Duration::from_hours(3)).await;
        assert_eq!(machine.fake.read_count.get(), 2);
    })
    .await;
}

// What GitHub tells about the App. The requests and answers are those of
// the GitHub REST API documentation: "List installations for the
// authenticated app", "Create an installation access token for an app" and
// "List repositories accessible to the app installation".

const INSTALLATION_TOKEN: &str = "installation-value-for-tests";

fn no_wait() -> Duration {
    Duration::ZERO
}

/// A server with the App of the tests, whose GitHub is `tls`.
pub(crate) fn source(tls: &TlsMock) -> Source {
    Source {
        api: Api::with_base(tls.url("/"), no_wait),
        client: tls.trusting_client(),
        clock: SystemTime::now,
    }
}

/// GitHub answers the list of the installations with `answer`, `calls`
/// times.
pub(crate) async fn installations(
    tls: &TlsMock,
    answer: ResponseTemplate,
    calls: impl Into<Times>,
) {
    Mock::given(method("GET"))
        .and(path("/app/installations"))
        .respond_with(answer)
        .expect(calls)
        .mount(tls.server())
        .await;
}

pub(crate) fn installed_in(accounts: &[(u64, &str)]) -> ResponseTemplate {
    let list: Vec<_> = accounts
        .iter()
        .map(|(id, login)| json!({ "id": id, "account": { "login": login } }))
        .collect();
    ResponseTemplate::new(200).set_body_json(list)
}

/// GitHub gives the token of `installation`, `calls` times.
pub(crate) async fn tokens(tls: &TlsMock, installation: u64, calls: impl Into<Times>) {
    let answer = ResponseTemplate::new(201).set_body_json(json!({
        "token": INSTALLATION_TOKEN,
        "expires_at": "2016-07-11T22:14:10Z",
    }));
    Mock::given(method("POST"))
        .and(path(format!(
            "/app/installations/{installation}/access_tokens"
        )))
        .respond_with(answer)
        .expect(calls)
        .mount(tls.server())
        .await;
}

/// GitHub lists the repositories `names` of `total` to the installation.
pub(crate) async fn repositories(tls: &TlsMock, total: usize, names: &[&str]) {
    let one = |name: &&str| {
        json!({
            "id": 1,
            "name": name,
            "full_name": format!("example-owner/{name}"),
            "owner": { "login": "example-owner" },
        })
    };
    let list: Vec<_> = names.iter().map(one).collect();
    let answer = ResponseTemplate::new(200).set_body_json(json!({
        "total_count": total,
        "repository_selection": "selected",
        "repositories": list,
    }));
    Mock::given(method("GET"))
        .and(path("/installation/repositories"))
        .and(header(
            "authorization",
            format!("Bearer {INSTALLATION_TOKEN}"),
        ))
        .respond_with(answer)
        .mount(tls.server())
        .await;
}

#[tokio::test(flavor = "current_thread")]
async fn the_repositories_are_those_of_the_installation_in_the_account_of_the_owner() {
    let tls = TlsMock::start().await;
    let data = TempDir::new().unwrap();
    connect_example(data.path());
    // GitHub writes the name of an account in the case that its owner chose.
    let accounts = [(12, "example-org"), (11, "Example-Owner")];
    installations(&tls, installed_in(&accounts), 1).await;
    tokens(&tls, 11, 1).await;
    // The installation in another account is never used.
    tokens(&tls, 12, 0).await;
    repositories(&tls, 1, &["repo-a"]).await;

    let source = source(&tls);
    let selection = source
        .read(&AppStore::new(data.path()))
        .await
        .unwrap()
        .unwrap();
    let found = selection.repositories.iter().map(|one| one.url.clone());
    assert_eq!(found.collect::<Vec<_>>(), urls(&[REPO_A]));
    assert_eq!(selection.token.unwrap().expose(), INSTALLATION_TOKEN);
}

#[tokio::test(flavor = "current_thread")]
async fn an_app_that_is_installed_nowhere_may_see_no_repository() {
    let tls = TlsMock::start().await;
    let data = TempDir::new().unwrap();
    connect_example(data.path());
    installations(&tls, installed_in(&[]), 1).await;

    let source = source(&tls);
    let selection = source
        .read(&AppStore::new(data.path()))
        .await
        .unwrap()
        .unwrap();
    assert_eq!(selection.repositories, []);
    assert!(selection.token.is_none());
    let token = source.token(&selection, &urls(&[REPO_A])[0]).await;
    assert!(token.is_err());
}

/// The App is private, so only the account that owns it can install it, and
/// GitHub names that account by its new name after a rename. An empty list
/// would close every registration of the account.
#[tokio::test(flavor = "current_thread")]
async fn an_app_whose_account_has_another_name_is_a_failure_and_no_empty_list() {
    let tls = TlsMock::start().await;
    let data = TempDir::new().unwrap();
    connect_example(data.path());
    installations(&tls, installed_in(&[(12, "renamed-owner")]), 1).await;
    tokens(&tls, 12, 0).await;
    let read = source(&tls).read(&AppStore::new(data.path())).await;
    let failure = read.err().unwrap();
    assert!(failure.contains("example-owner"), "{failure}");
}

/// An answer that only looks like "no repository" would close every
/// registration that was opened for the App.
#[tokio::test(flavor = "current_thread")]
async fn an_answer_of_github_that_cannot_be_used_is_a_failure_and_no_empty_list() {
    let refused = ResponseTemplate::new(401).set_body_json(json!({ "message": "Bad credentials" }));
    let tls = TlsMock::start().await;
    let data = TempDir::new().unwrap();
    connect_example(data.path());
    installations(&tls, refused, 1..).await;
    tokens(&tls, 11, 0).await;
    assert!(
        source(&tls)
            .read(&AppStore::new(data.path()))
            .await
            .is_err()
    );
}

#[tokio::test(flavor = "current_thread")]
async fn a_list_of_repositories_that_cannot_be_used_is_a_failure_and_no_shorter_list() {
    // More repositories than are read, and names that are no names of a
    // repository.
    for (total, names) in [(1001, vec!["repo-a"]), (1, vec![".."]), (1, vec!["a/b"])] {
        let tls = TlsMock::start().await;
        let data = TempDir::new().unwrap();
        connect_example(data.path());
        installations(&tls, installed_in(&[(11, "example-owner")]), 1).await;
        tokens(&tls, 11, 1).await;
        repositories(&tls, total, &names).await;
        let read = source(&tls).read(&AppStore::new(data.path())).await;
        assert!(read.is_err(), "{total} {names:?}");
    }
}

#[tokio::test(flavor = "current_thread")]
async fn a_file_of_the_app_that_cannot_be_used_is_a_failure_before_any_request() {
    let tls = TlsMock::start().await;
    installations(&tls, installed_in(&[(11, "example-owner")]), 0).await;

    // A server without an App has nothing to read.
    let data = TempDir::new().unwrap();
    let read = source(&tls).read(&AppStore::new(data.path())).await;
    assert!(matches!(read, Ok(None)));

    let file = data.path().join("github-app.json");
    connect_example(data.path());
    set_mode(&file, 0o644);
    let before = fs::read(&file).unwrap();
    assert!(
        source(&tls)
            .read(&AppStore::new(data.path()))
            .await
            .is_err()
    );
    assert_eq!(fs::read(&file).unwrap(), before);

    fs::remove_file(&file).unwrap();
    files::write_private(&file, b"{").unwrap();
    assert!(
        source(&tls)
            .read(&AppStore::new(data.path()))
            .await
            .is_err()
    );
    assert_eq!(fs::read(&file).unwrap(), b"{");
}

// Several accounts.

const ORG_A: &str = "https://github.com/example-org/repo-a";
const ORG_B: &str = "https://github.com/example-org/repo-b";

/// A machine that is connected with the accounts `example-owner` (the App 7)
/// and `example-org` (the App 8).
struct Connected {
    root: TempDir,
    owner: Fake,
    org: Fake,
    removed: Fake,
    resting: Cell<bool>,
    turn: watch::Sender<bool>,
    seen: SeenAccounts,
    asked: Rc<Notify>,
    log: Rc<RefCell<Console>>,
    sides: Rc<Sides>,
}

/// The work of one account of [`Connected`].
struct OfAccount<'a>(&'a Fake, Option<Account>);

impl Work for OfAccount<'_> {
    async fn read(&self) -> Result<Option<Selection>, String> {
        // As the files of the App tell.
        let store = self.1.as_ref().map(|account| &account.store);
        if let Some(store) = store {
            let app = store.app().map_err(|error| error.to_string())?;
            if app.is_none() {
                return Ok(None);
            }
        }
        (&self.0).read().await
    }

    async fn token(&self, url: &GitHubUrl) -> Result<Secret, String> {
        (&self.0).token(url).await
    }

    async fn present(&self, url: &GitHubUrl) -> Result<Option<GitHubUrl>, String> {
        (&self.0).present(url).await
    }

    fn is_there(&self) -> bool {
        self.1.as_ref().is_none_or(|it| it.store.is_taken())
    }

    fn add(
        &self,
        addition: &Addition,
        token: Secret,
    ) -> Result<oneshot::Receiver<Outcome>, OperationError> {
        (&self.0).add(addition, token)
    }

    fn close(&self, name: &str) -> Result<oneshot::Receiver<Outcome>, OperationError> {
        (&self.0).close(name)
    }
}

impl<'a> Works for &'a Connected {
    type Work = OfAccount<'a>;

    fn of(&self, account: Option<&Account>) -> OfAccount<'a> {
        let fake = match account.map(|account| account.id.as_str()) {
            None => &self.removed,
            Some("7") => &self.owner,
            Some(_) => &self.org,
        };
        OfAccount(fake, account.cloned())
    }

    fn is_resting(&self) -> bool {
        self.resting.get()
    }
}

impl Connected {
    fn new(owner: &[&'static str], org: &[&'static str]) -> Self {
        let root = TempDir::new().unwrap();
        connect_example(root.path());
        connect_account(root.path(), 8, "example-org");
        let fake = |reads: &[&'static str], next_id: u64| {
            let fake = Fake::new(root.path(), &[Ok(Some(reads.to_vec()))]);
            fake.next_id.set(next_id);
            fake
        };
        Self {
            owner: fake(owner, 40),
            org: fake(org, 80),
            removed: fake(&[], 0),
            sides: Rc::new(Sides::new(
                Apps::new(root.path()),
                Marks::of_center(root.path()),
            )),
            root,
            resting: Cell::new(false),
            turn: watch::Sender::new(true),
            seen: SeenAccounts::default(),
            asked: Rc::default(),
            log: Rc::default(),
        }
    }

    fn apps(&self) -> Apps {
        Apps::new(self.root.path())
    }

    async fn while_following(&self, owner: impl Future<Output = ()>) {
        self.while_following_at(FAST, owner).await;
    }

    /// Runs `owner` while the accounts are followed at `pace`.
    async fn while_following_at(&self, pace: Pace, owner: impl Future<Output = ()>) {
        let syncs = AccountSyncs {
            works: self,
            sides: Rc::clone(&self.sides),
            store: self.owner.store.clone(),
            machine: MACHINE.to_owned(),
            is_on: self.turn.subscribe(),
            seen: Rc::clone(&self.seen),
            asked: Rc::clone(&self.asked),
            clock: || UNIX_EPOCH + Duration::from_secs(1_700_000_000),
        };
        tokio::select! {
            ended = syncs.follow(pace, &self.log) => panic!("the following ended: {ended:?}"),
            () = owner => {}
        }
    }

    /// Lets GitHub answer `read` for the account of `fake` from now on, and
    /// waits until a look used it.
    async fn now_reads(&self, fake: &Fake, read: Result<Option<Vec<&'static str>>, String>) {
        fake.reads.replace(VecDeque::from([read]));
        self.asked.notify_one();
        tokio::time::sleep(Duration::from_secs(1)).await;
    }

    /// One look at what the center gives, which `fake` tells.
    async fn look_at_center(&self, fake: &Fake) {
        let mut sync = AppSync {
            work: fake,
            chooser: Chooser::Center,
            store: self.owner.store.clone(),
            marks: self.sides.center.clone(),
            sides: Rc::clone(&self.sides),
            machine: MACHINE.to_owned(),
            is_on: watch::Sender::new(true).subscribe(),
            seen: Seen::default(),
            asked: Rc::default(),
            clock: || UNIX_EPOCH + Duration::from_secs(1_700_000_000),
            told: BTreeSet::new(),
        };
        let read = sync.look(FAST, &self.log).await.unwrap();
        assert!(read.is_none_or(|read| read.failure.is_none()));
    }

    fn remove(&self, id: &str) {
        self.apps().remove(id).unwrap();
        self.asked.notify_one();
    }

    fn registrations(&self) -> Vec<String> {
        self.owner.store.names().unwrap()
    }
}

const SHORT: Duration = Duration::from_secs(1);

/// The rule that everything else rests on: what one account lists never
/// closes a registration of another one.
#[tokio::test(flavor = "current_thread", start_paused = true)]
async fn only_the_account_of_a_registration_can_close_it() {
    let server = Connected::new(&[REPO_A], &[ORG_A, ORG_B]);
    let all = [
        "example-host-example-org-repo-a",
        "example-host-repo-a",
        "example-host-repo-b",
    ];
    server
        .while_following(async {
            tokio::time::sleep(SHORT).await;
            assert_eq!(server.registrations(), all);
            let seen = server.seen.borrow().clone();
            let count = |id: &str| seen[id].repositories;
            assert_eq!((count("7"), count("8")), (Some(1), Some(2)));

            // An account that cannot be read closes nothing, and neither does
            // the other one.
            let down = Err("GitHub answered 401".to_owned());
            server.now_reads(&server.org, down).await;
            assert_eq!(server.registrations(), all);
            let failure = server.seen.borrow()["8"].failure.clone();
            assert_eq!(failure.as_deref(), Some("GitHub answered 401"));
            assert_eq!(server.seen.borrow()["7"].failure, None);

            // Only its own registration goes, after a second read.
            let before = server.owner.read_count.get();
            server.now_reads(&server.owner, Ok(Some(vec![]))).await;
            assert_eq!(server.owner.read_count.get(), before + 2);
            assert_eq!(*server.owner.closed.borrow(), ["example-host-repo-a"]);
            assert_eq!(server.registrations(), [all[0], all[2]]);

            server.now_reads(&server.org, Ok(Some(vec![ORG_B]))).await;
            assert_eq!(server.registrations(), ["example-host-repo-b"]);
        })
        .await;
    // Each look at the healthy account would make the failure news again.
    let line =
        "The repositories of the GitHub App of example-org were not read: GitHub answered 401";
    assert_eq!(server.log.borrow().errors, [line]);
    assert_eq!(*server.removed.closed.borrow(), [] as [&str; 0]);
}

/// The owner removed the account and wants none of its jobs, also while the
/// server does not follow the choice of repositories.
#[tokio::test(flavor = "current_thread", start_paused = true)]
async fn a_removed_account_loses_only_the_registrations_opened_for_it() {
    for is_on in [true, false] {
        let server = Connected::new(&[REPO_A], &[ORG_B]);
        server.owner.register("by-hand", ORG_A, 5);
        server
            .while_following(async {
                tokio::time::sleep(SHORT).await;
                assert_eq!(server.registrations().len(), 3);
                server.turn.send_replace(is_on);
                tokio::time::sleep(SHORT).await;
                let reads = server.org.read_count.get();
                server.remove("8");
                tokio::time::sleep(SHORT).await;
                assert_eq!(server.registrations(), ["by-hand", "example-host-repo-a"]);
                assert_eq!(*server.removed.closed.borrow(), ["example-host-repo-b"]);
                assert_eq!(server.org.read_count.get(), reads);
                assert!(!server.seen.borrow().contains_key("8"));
            })
            .await;
        let line = "The registration example-host-repo-b was closed, because its GitHub account \
                    is connected no more.";
        let written = server.log.borrow().output().to_owned();
        assert!(written.contains(line), "{written}");
    }
}

/// GitHub still lists a closed registration, so only its number lets the
/// server take the name again. The account has a new App by then.
#[tokio::test(flavor = "current_thread", start_paused = true)]
async fn an_account_that_is_connected_again_gets_its_registrations_back() {
    let server = Connected::new(&[REPO_A], &[ORG_A]);
    let name = "example-host-example-org-repo-a";
    server
        .while_following(async {
            tokio::time::sleep(SHORT).await;
            server.remove("8");
            tokio::time::sleep(SHORT).await;
            assert_eq!(server.registrations(), ["example-host-repo-a"]);

            connect_account(server.root.path(), 9, "Example-Org");
            tokio::time::sleep(FAST.soon + SHORT).await;
            assert_eq!(server.registrations(), [name, "example-host-repo-a"]);
            assert_eq!(*server.org.replaced.borrow(), [format!("{name} 80")]);
        })
        .await;
}

#[tokio::test(flavor = "current_thread", start_paused = true)]
async fn an_account_that_is_back_before_the_close_keeps_its_registrations() {
    let server = Connected::new(&[REPO_A], &[ORG_A]);
    server
        .while_following(async {
            tokio::time::sleep(SHORT).await;
            server.remove("8");
            connect_account(server.root.path(), 9, "example-org");
            tokio::time::sleep(FAST.soon + SHORT).await;
            assert_eq!(server.registrations().len(), 2);
            assert_eq!(*server.removed.closed.borrow(), [] as [&str; 0]);
            assert_eq!(server.org.added.borrow().len(), 1);
            // The new App can close it later.
            server.now_reads(&server.org, Ok(Some(vec![]))).await;
            assert_eq!(server.registrations(), ["example-host-repo-a"]);
        })
        .await;
}

/// The registrations of a large account open for minutes, and the owner may
/// remove it meanwhile.
#[tokio::test(flavor = "current_thread", start_paused = true)]
async fn an_account_that_is_removed_while_its_registrations_open_keeps_none() {
    for id in ["7", "8"] {
        let server = Connected::new(&[REPO_A, REPO_B], &[ORG_A, ORG_B]);
        let fake = if id == "7" {
            &server.owner
        } else {
            &server.org
        };
        let pace = Pace {
            between: SHORT,
            ..FAST
        };
        server
            .while_following_at(pace, async {
                while fake.added.borrow().is_empty() {
                    tokio::time::sleep(Duration::from_millis(1)).await;
                }
                server.remove(id);
                tokio::time::sleep(FAST.soon + SHORT * 4).await;
                assert_eq!(fake.added.borrow().len(), 1);
                assert_eq!(*server.removed.closed.borrow(), *fake.added.borrow());
                assert_eq!(server.registrations().len(), 2);
            })
            .await;
    }
}

/// The account whose file cannot be read may be the owner of any mark.
#[tokio::test(flavor = "current_thread", start_paused = true)]
async fn nothing_is_closed_for_a_removed_account_while_another_one_is_unknown() {
    let server = Connected::new(&[REPO_A], &[ORG_B]);
    let file = server.root.path().join("github-app.json");
    server
        .while_following(async {
            tokio::time::sleep(SHORT).await;
            let good = fs::read(&file).unwrap();
            files::write_private(&file, b"{").unwrap();
            server.remove("8");
            tokio::time::sleep(SHORT).await;
            assert_eq!(server.registrations().len(), 2);
            files::write_private(&file, &good).unwrap();
            tokio::time::sleep(FAST.interval + FAST.soon).await;
            assert_eq!(server.registrations(), ["example-host-repo-a"]);
        })
        .await;
}

/// Earlier versions have no way to remove an account but to delete its file,
/// and keep the registrations then.
#[tokio::test(flavor = "current_thread", start_paused = true)]
async fn a_file_of_an_app_that_is_taken_away_by_hand_closes_nothing() {
    let server = Connected::new(&[REPO_A], &[ORG_B]);
    server
        .while_following(async {
            tokio::time::sleep(SHORT).await;
            fs::remove_file(server.root.path().join("github-app.json")).unwrap();
            fs::remove_file(account(server.root.path(), 8).store.path()).unwrap();
            server.asked.notify_one();
            tokio::time::sleep(FAST.interval * 2).await;
            assert_eq!(server.registrations().len(), 2);
            assert!(server.seen.borrow().is_empty());

            // The first App file is free, but not for another account: its
            // look would close what was opened for the one before.
            connect_account(server.root.path(), 9, "third-org");
            tokio::time::sleep(FAST.soon + SHORT).await;
            assert_eq!(server.org.read_count.get(), 2);
            assert!(
                server
                    .registrations()
                    .contains(&"example-host-repo-a".to_owned())
            );
            // The account itself gets its registrations back.
            connect_example(server.root.path());
            server.now_reads(&server.owner, Ok(Some(vec![]))).await;
            tokio::time::sleep(FAST.soon).await;
            assert_eq!(server.registrations(), ["example-host-repo-b"]);
        })
        .await;
}

/// The Apps of the center choose the repositories of a member.
#[tokio::test(flavor = "current_thread", start_paused = true)]
async fn the_accounts_of_a_member_are_not_read() {
    let server = Connected::new(&[REPO_A], &[ORG_B]);
    server.resting.set(true);
    server
        .while_following(async {
            tokio::time::sleep(FAST.interval * 2).await;
            assert_eq!(server.owner.read_count.get(), 0);
            assert_eq!(server.org.read_count.get(), 0);
            server.resting.set(false);
            tokio::time::sleep(FAST.soon + SHORT).await;
            assert_eq!(server.registrations().len(), 2);
        })
        .await;
}

/// An account that the owner does not finish must not slow the others down
/// or make them ask GitHub every few seconds.
#[tokio::test(flavor = "current_thread", start_paused = true)]
async fn each_account_is_read_at_its_own_pace() {
    let server = Connected::new(&[REPO_A], &[]);
    server.org.is_nowhere.set(true);
    server
        .while_following(async {
            tokio::time::sleep(Duration::from_mins(50)).await;
            assert_eq!(server.org.read_count.get(), 4);
            assert_eq!(server.owner.read_count.get(), 1);
        })
        .await;
}

// The accounts of a server and its center.

/// GitHub still lists the registration that this server closed, whoever chose
/// its repository before. Without its number the server takes it for the one
/// of another machine.
#[tokio::test(flavor = "current_thread", start_paused = true)]
async fn a_server_takes_its_own_names_over_between_its_app_and_a_center() {
    const NAME: &str = "example-host-repo-a";
    let machine = Connected::new(&[REPO_A], &[]);
    machine
        .while_following(async {
            tokio::time::sleep(SHORT).await;
            assert_eq!(machine.registrations(), [NAME]);
            machine.resting.set(true);
            machine.remove("7");
            tokio::time::sleep(SHORT).await;
        })
        .await;
    assert_eq!(machine.registrations(), [""; 0]);

    let center = Fake::new(
        machine.root.path(),
        &[Ok(Some(vec![REPO_A])), Ok(Some(vec![]))],
    );
    center.next_id.set(60);
    machine.look_at_center(&center).await;
    assert_eq!(center.replaced.take(), [format!("{NAME} 40")]);
    assert_eq!(machine.registrations(), [NAME]);
    for removed in machine.apps().removed().unwrap() {
        assert_eq!(Marks::new(removed).read().unwrap(), []);
    }

    // The server leaves the center and has its own App again.
    machine.look_at_center(&center).await;
    assert_eq!(machine.registrations(), [""; 0]);
    connect_example(machine.root.path());
    machine.resting.set(false);
    machine
        .while_following(async { tokio::time::sleep(SHORT).await })
        .await;
    assert_eq!(machine.owner.replaced.take(), [format!("{NAME} 60")]);
    assert_eq!(machine.sides.center.read().unwrap(), []);
}

/// What one side opened stays the one of it, and so does a mark of a
/// repository that the other side does not choose.
#[tokio::test(flavor = "current_thread", start_paused = true)]
async fn only_the_closed_marks_of_the_chosen_repositories_are_taken_over() {
    let machine = Connected::new(&[], &[]);
    let own = Marks::new(account(machine.root.path(), 7).marks);
    machine.owner.register("open", REPO_A, 7);
    machine.owner.register("half-closed", ORG_A, 9);
    let before = [
        mark("open", REPO_A, 7),
        closed(mark("other", ORG_B, 8)),
        // The process ended between this mark and the close.
        closed(mark("half-closed", ORG_A, 9)),
    ];
    own.write(&before).unwrap();
    let center = Fake::new(
        machine.root.path(),
        &[Ok(Some(vec![REPO_A, ORG_A])), Ok(Some(vec![]))],
    );
    machine.look_at_center(&center).await;
    machine.look_at_center(&center).await;
    assert_eq!(own.read().unwrap(), before);
    assert_eq!(machine.sides.center.read().unwrap(), []);
    assert_eq!(machine.registrations(), ["half-closed", "open"]);
}

#[tokio::test(flavor = "current_thread", start_paused = true)]
async fn a_stop_between_the_two_writes_of_a_move_leaves_one_mark() {
    let machine = Connected::new(&[], &[]);
    let own = Marks::new(account(machine.root.path(), 7).marks);
    let moved = closed(mark("example-host-repo-b", REPO_B, 7));
    own.write(std::slice::from_ref(&moved)).unwrap();
    machine.sides.center.write(&[moved]).unwrap();
    let center = Fake::new(machine.root.path(), &[Ok(Some(vec![REPO_B]))]);
    machine.look_at_center(&center).await;
    assert_eq!(center.replaced.take(), ["example-host-repo-b 7"]);
    assert_eq!(own.read().unwrap(), []);
    let opened = [mark("example-host-repo-b", REPO_B, 40)];
    assert_eq!(machine.sides.center.read().unwrap(), opened);
}

/// A look keeps its marks in memory and writes them again, so a move from
/// its file in between would be undone.
#[tokio::test(flavor = "current_thread", start_paused = true)]
async fn a_look_of_the_other_side_waits_for_the_end_of_the_one_that_runs() {
    let machine = Connected::new(&[REPO_A], &[]);
    machine.owner.is_cut.set(true);
    let center = Fake::new(machine.root.path(), &[Ok(Some(vec![REPO_B]))]);
    machine
        .while_following(async {
            tokio::time::sleep(SHORT).await;
            assert_eq!(machine.owner.added.borrow().len(), 1);
            let look = machine.look_at_center(&center);
            tokio::time::timeout(SHORT, look).await.unwrap_err();
            assert_eq!(center.read_count.get(), 0);
            // The operation of the first one ends.
            machine.owner.untold.take();
            machine.look_at_center(&center).await;
        })
        .await;
    assert_eq!(center.added.take(), ["example-host-repo-b"]);
}

/// Another side with a broken file does not stop this one.
#[tokio::test(flavor = "current_thread", start_paused = true)]
async fn a_broken_file_of_the_other_side_is_told_once_and_stops_nothing() {
    let machine = Machine::new(&[Ok(Some(vec![REPO_A]))]);
    let center = Marks::of_center(machine.root.path());
    files::write_private_for_owner(&center.path, b"{").unwrap();
    let mut sync = machine.sync();
    machine.look_of(&mut sync).await;
    machine.look_of(&mut sync).await;
    assert_eq!(machine.registrations(), ["example-host-repo-a"]);
    assert_eq!(machine.warnings().len(), 1, "{:?}", machine.warnings());
    assert_eq!(fs::read(&center.path).unwrap(), b"{");
}

// A repository with a new name. GitHub lists the new one, and the
// registration has the old one.

const RENAMED: &str = "https://github.com/example-owner/renamed";

/// A machine with the registration of the repository `REPO_A`, whose App
/// may see `reads` from then on.
async fn with_a(reads: &[Vec<&'static str>]) -> Machine {
    let machine = Machine::new(&[Ok(Some(vec![REPO_A]))]);
    machine.look().await;
    assert_eq!(machine.registrations(), ["example-host-repo-a"]);
    let reads = reads.iter().cloned().map(|read| Ok(Some(read)));
    machine.fake.reads.replace(reads.collect());
    machine.fake.added.take();
    machine
}

fn is_called(machine: &Machine, old: &'static str, answer: Result<&'static str, &str>) {
    let answer = answer.map_err(str::to_owned);
    machine.fake.names.borrow_mut().insert(old, answer);
}

/// The settings of a registration belong to its name.
#[tokio::test(flavor = "current_thread", start_paused = true)]
async fn a_renamed_repository_keeps_its_registration() {
    let machine = with_a(&[vec![RENAMED, REPO_B]]).await;
    is_called(&machine, REPO_A, Ok(RENAMED));
    let before = machine.marks().read().unwrap();
    for _ in 0..3 {
        machine.look().await;
    }
    let both = ["example-host-repo-a", "example-host-repo-b"];
    assert_eq!(machine.registrations(), both);
    assert_eq!(machine.fake.added.take(), ["example-host-repo-b"]);
    assert_eq!(machine.fake.closed.take(), [""; 0]);
    assert_eq!(machine.marks().read().unwrap()[..1], before);

    // It is taken out of the choice under its new name.
    machine.fake.reads.replace([Ok(Some(vec![REPO_B]))].into());
    machine.look().await;
    assert_eq!(machine.registrations(), ["example-host-repo-b"]);
}

#[tokio::test(flavor = "current_thread", start_paused = true)]
async fn a_repository_out_of_the_choice_is_closed_whatever_its_name_is() {
    for answer in [Some(Ok(RENAMED)), Some(Ok(REPO_A)), None] {
        let machine = with_a(&[vec![REPO_B]]).await;
        if let Some(answer) = answer {
            is_called(&machine, REPO_A, answer);
        }
        machine.look().await;
        assert_eq!(machine.registrations(), ["example-host-repo-b"]);
        assert_eq!(machine.fake.closed.take(), ["example-host-repo-a"]);
    }
}

#[tokio::test(flavor = "current_thread", start_paused = true)]
async fn nothing_closes_or_opens_while_github_does_not_tell_the_name() {
    let machine = with_a(&[vec![RENAMED]]).await;
    is_called(&machine, REPO_A, Err("no answer"));
    let mut sync = machine.sync();
    for _ in 0..2 {
        machine.look_of(&mut sync).await;
    }
    assert_eq!(machine.registrations(), ["example-host-repo-a"]);
    assert_eq!(machine.fake.added.take(), [""; 0]);
    let warnings = machine.warnings();
    assert_eq!(warnings.len(), 1, "{warnings:?}");
    assert!(warnings[0].contains("no answer"));
}

/// A rename always brings a repository that has no registration here.
#[tokio::test(flavor = "current_thread", start_paused = true)]
async fn github_is_not_asked_for_names_when_no_repository_is_new() {
    let machine = with_a(&[vec![]]).await;
    machine.look().await;
    assert_eq!(machine.registrations(), [""; 0]);
    assert_eq!(machine.fake.name_count.get(), 0);
}

#[tokio::test(flavor = "current_thread", start_paused = true)]
async fn a_rename_between_the_two_reads_of_a_look_closes_nothing() {
    let machine = with_a(&[vec![], vec![RENAMED]]).await;
    is_called(&machine, REPO_A, Ok(RENAMED));
    machine.look().await;
    machine.look().await;
    assert_eq!(machine.registrations(), ["example-host-repo-a"]);
    assert_eq!(machine.fake.closed.take(), [""; 0]);
}
