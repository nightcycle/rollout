//! A save of state that is sent again after an attempt that may have been carried out (round 15, the
//! twelfth reading's finding 2). A child of `import_tests`, which holds the harness.
//!
//! Import has found a pass and its icon, has put them in the project, and saves the state. The save
//! is a conditional PATCH, which the client treats as safe to repeat. Roblox carries the first attempt
//! out and answers 503; the sender sends it again; the second attempt carries the etag from before
//! the first, which the first made stale, and is refused (412). Import took that for "the store
//! refused the save", put `rollout.yml` and the icon back and said "Nothing was written", while the
//! state held the bindings: the next plan removed the pass.
//!
//! These tests use the real client, sender, data store and classification; only the transport is
//! scripted. Nothing leaves the process.

#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use std::collections::VecDeque;

use super::*;

/// What one attempt to save the state does. An attempt that is not scripted is a plain conditional
/// write: carried out and answered 200 when its etag is the current one, refused as stale (412) when
/// it is not.
#[derive(Clone)]
enum Attempt {
    /// Roblox carries the save out, and answers with this status.
    CarriedOut(u16),
    /// Roblox carries the save out, and the answer never comes: the connection drops.
    CarriedOutAnswerLost,
    /// Roblox carries the save out, another writer saves `State` after it, and the answer is this
    /// status.
    CarriedOutThenOvertaken(u16, State),
    /// Roblox does not carry the save out, and answers with this status.
    Answered(u16),
    /// Another writer saves `State` first; then Roblox answers with this status, without carrying
    /// the save out.
    OvertakenThenAnswered(u16, State),
}

#[derive(Default)]
struct Entry {
    state: Option<Value>,
    version: u64,
    attempts: VecDeque<Attempt>,
    log: Vec<String>,
}

/// The state entry of a data store, which answers as Roblox does and fails as the script says.
#[derive(Clone, Default)]
struct DataStore(Arc<Mutex<Entry>>);

fn reply(status: u16, body: Value) -> HttpResponse {
    HttpResponse {
        status,
        headers: vec![("content-type".to_owned(), "application/json".to_owned())],
        body: serde_json::to_vec(&body).unwrap(),
    }
}

impl DataStore {
    fn seed(&self, state: &State) {
        let mut entry = self.0.lock().unwrap();
        entry.state = Some(state.to_value());
        entry.version = 1;
    }

    fn script(&self, attempts: impl IntoIterator<Item = Attempt>) {
        self.0.lock().unwrap().attempts.extend(attempts);
    }

    /// Another writer saves `other`.
    fn overtake(&self, other: &State) {
        let mut entry = self.0.lock().unwrap();
        entry.state = Some(other.to_value());
        entry.version += 1;
    }

    fn stored(&self) -> Option<State> {
        self.0
            .lock()
            .unwrap()
            .state
            .clone()
            .map(|value| State::from_value(value).unwrap().0)
    }

    fn log(&self) -> Vec<String> {
        self.0.lock().unwrap().log.clone()
    }

    fn forget_the_log(&self) {
        self.0.lock().unwrap().log.clear();
    }
}

impl Transport for DataStore {
    async fn send(&self, request: &HttpRequest) -> Result<HttpResponse, TransportError> {
        let mut entry = self.0.lock().unwrap();
        let body = match &request.body {
            Some(rollout_http::Body::Json(value)) => value.clone(),
            _ => Value::Null,
        };
        let current = format!("e{}", entry.version);
        match request.method {
            Method::Get => {
                entry.log.push("GET state".to_owned());
                Ok(match entry.state.clone() {
                    Some(value) => reply(200, json!({"etag": current, "value": value})),
                    None => reply(404, json!({"message": "missing"})),
                })
            }
            Method::Patch => {
                let stale = body["etag"] != json!(current);
                let attempt = entry.attempts.pop_front();
                let carry_out = |entry: &mut Entry| {
                    entry.version += 1;
                    entry.state = Some(body["value"].clone());
                };
                let overtake = |entry: &mut Entry, other: &State| {
                    entry.version += 1;
                    entry.state = Some(other.to_value());
                };
                match attempt {
                    Some(Attempt::CarriedOut(status)) if !stale => {
                        carry_out(&mut entry);
                        entry
                            .log
                            .push(format!("PATCH {current}: carried out, answered {status}"));
                        Ok(reply(status, json!({"message": "failed after it wrote"})))
                    }
                    Some(Attempt::CarriedOutAnswerLost) if !stale => {
                        carry_out(&mut entry);
                        entry
                            .log
                            .push(format!("PATCH {current}: carried out, answer lost"));
                        Err(TransportError::Timeout)
                    }
                    Some(Attempt::CarriedOutThenOvertaken(status, other)) if !stale => {
                        carry_out(&mut entry);
                        overtake(&mut entry, &other);
                        entry.log.push(format!(
                            "PATCH {current}: carried out, overtaken, answered {status}"
                        ));
                        Ok(reply(status, json!({"message": "failed after it wrote"})))
                    }
                    Some(Attempt::Answered(status)) => {
                        entry.log.push(format!(
                            "PATCH {current}: not carried out, answered {status}"
                        ));
                        Ok(reply(status, json!({"message": "no"})))
                    }
                    Some(Attempt::OvertakenThenAnswered(status, other)) => {
                        overtake(&mut entry, &other);
                        entry.log.push(format!(
                            "PATCH {current}: overtaken, not carried out, answered {status}"
                        ));
                        Ok(reply(status, json!({"message": "no"})))
                    }
                    // A scripted attempt that is carried out meets a version that moved: refused.
                    Some(_) | None if stale => {
                        entry.log.push(format!(
                            "PATCH {}: refused as stale (now {current})",
                            body["etag"]
                        ));
                        Ok(reply(
                            412,
                            json!({"code": "ABORTED", "message": "etag mismatch"}),
                        ))
                    }
                    Some(_) | None => {
                        carry_out(&mut entry);
                        entry
                            .log
                            .push(format!("PATCH {current}: carried out, answered 200"));
                        Ok(reply(
                            200,
                            json!({"etag": format!("e{}", entry.version), "value": body["value"]}),
                        ))
                    }
                }
            }
            _ => Ok(reply(404, json!({"message": "no route"}))),
        }
    }
}

/// Roblox as the import sees it: the experience's own routes, and the data store.
#[derive(Clone)]
struct Both {
    router: Router,
    store: DataStore,
}

impl Transport for Both {
    async fn send(&self, request: &HttpRequest) -> Result<HttpResponse, TransportError> {
        if request.url.contains("/data-stores/") {
            return self.store.send(request).await;
        }
        self.router.send(request).await
    }
}

fn context_over<T: Transport>(dir: &Dir, transport: T) -> crate::context::Context<T, FakeClock> {
    let project = crate::context::read_project(&dir.0).unwrap().unwrap();
    let environment = project.environment("production").unwrap().clone();
    let mut err = Vec::new();
    runtime()
        .block_on(crate::context::build_context(
            &dir.0,
            &project,
            environment,
            &lookup,
            rollout_client::Credentials::from_lookup(lookup),
            transport,
            FakeClock::new(),
            &mut err,
        ))
        .unwrap()
}

/// What another writer saves: the experience, and a pass of its own.
fn another_writers_state() -> State {
    let mut other = State::new();
    other.bind("experience", "100");
    other.bind("passes.other", "777");
    other.stamp("another writer", "2026-12-02T09:00:00Z");
    other.stamp("another writer", "2026-12-02T09:30:00Z");
    other
}

/// An import that has found a pass with an icon, has staged the icon, and is about to put it in the
/// project and save the state it read (serial 1, at version `e1`).
struct Saving {
    dir: Dir,
    store: DataStore,
    context: crate::context::Context<Both, FakeClock>,
    staging: rollout_engine::Staging,
    project: rollout_engine::Project,
    result: rollout_engine::ImportResult,
    yml_before: Vec<u8>,
}

impl Saving {
    fn new() -> Self {
        let dir = Dir::with_yml(DATA_STORE);
        let store = DataStore::default();
        let mut seeded = State::new();
        seeded.bind("experience", "100");
        seeded.stamp("an earlier run", "2026-12-01T08:00:00Z");
        store.seed(&seeded);
        let transport = Both {
            router: scenario("100", "VIP"),
            store: store.clone(),
        };
        let context = context_over(&dir, transport);
        assert_eq!(context.state_version.as_deref(), Some("e1"));
        store.forget_the_log();
        let staging = rollout_engine::Staging::new(&dir.0, NOW, "retried");
        let (project, result) = a_pass_with_an_icon_staged(&dir, &staging);
        let yml_before = std::fs::read(dir.path("rollout.yml")).unwrap();
        Self {
            dir,
            store,
            context,
            staging,
            project,
            result,
            yml_before,
        }
    }

    fn save(&mut self) -> Result<(), String> {
        let writes = writes_of(
            &self.dir,
            &self.project,
            &self.result,
            true,
            Some(&self.yml_before),
        );
        runtime().block_on(crate::import::write_under_the_lock(
            &mut self.context,
            &self.staging,
            &writes,
            "production",
        ))
    }

    /// What the next plan makes of the project as it is now and the state as it is stored: each
    /// create and each removal, as `<what> <address>`.
    fn what_the_next_plan_creates_and_removes(&self) -> Vec<String> {
        let stored = self.store.stored().unwrap();
        let project = rollout_engine::Project::from_yaml_str(&self.dir.yml().unwrap()).unwrap();
        let environment = project.environment("production").unwrap().clone();
        let sections = project.resolved_sections(&environment.name);
        let planned = runtime()
            .block_on(rollout_engine::plan(
                &self.context.client,
                &rollout_engine::PlanInput {
                    definitions: &self.context.definitions,
                    sections: &sections,
                    state: &stored,
                    universe: "100",
                    project_dir: &self.dir.0,
                    other_tables: &[],
                    unknown_tables: &[],
                },
            ))
            .unwrap();
        planned
            .resources
            .iter()
            .filter(|resource| {
                matches!(
                    resource.action,
                    rollout_engine::Action::Remove | rollout_engine::Action::Create
                )
            })
            .map(|resource| format!("{:?} {}", resource.action, resource.address))
            .collect()
    }

    fn icon_is_in_the_project(&self) -> bool {
        self.dir.path("assets/passes/vip/icon.png").exists()
    }

    fn yml_names_the_pass(&self) -> bool {
        self.dir
            .yml()
            .is_some_and(|yml| yml.contains("icon: assets/passes/vip/icon.png"))
    }
}

#[test]
fn a_save_carried_out_and_refused_as_stale_on_its_retry_is_a_save_that_was_made() {
    // The twelfth review's `e1`. Round 13 put `rollout.yml` and the icon back and said "Nothing was
    // written" while the state bound `passes.vip`; the next plan removed the pass.
    let mut saving = Saving::new();
    saving.store.script([Attempt::CarriedOut(503)]);

    let saved = saving.save();

    assert_eq!(saved, Ok(()), "{saved:?}");
    // The attempts: carried out and answered 503, sent again and refused as stale, and a look at
    // the entry to see what it holds.
    assert_eq!(
        saving.store.log(),
        [
            "PATCH e1: carried out, answered 503",
            "PATCH \"e1\": refused as stale (now e2)",
            "GET state"
        ]
    );
    // `rollout.yml` and the icon are where import put them.
    assert!(saving.yml_names_the_pass(), "{:?}", saving.dir.yml());
    assert!(saving.icon_is_in_the_project());
    // The state binds the pass and its icon, at the serial this save was to make.
    let stored = saving.store.stored().unwrap();
    assert_eq!(stored.serial, 2);
    assert_eq!(stored.resource("passes.vip").unwrap().id, "555");
    assert!(
        stored
            .resource("passes.vip")
            .unwrap()
            .files
            .contains_key("icon")
    );
    // The version import holds is the one the stored state has, so a later save of this run goes on.
    // Import says that the save was made, and how it came to look like it was not.
    let notes = saving.context.store.take_notes();
    assert_eq!(notes.len(), 1, "{notes:?}");
    assert!(notes[0].contains("was made"), "{}", notes[0]);
    // Nothing is planned for the pass but what the project says of it: no removal, no second create.
    assert_eq!(
        saving.what_the_next_plan_creates_and_removes(),
        Vec::<String>::new()
    );
}

#[test]
fn the_same_when_the_answer_of_the_first_attempt_never_came() {
    // The connection dropped after the request had been carried out.
    let mut saving = Saving::new();
    saving.store.script([Attempt::CarriedOutAnswerLost]);

    let saved = saving.save();

    assert_eq!(saved, Ok(()), "{saved:?}");
    assert!(saving.yml_names_the_pass());
    assert!(saving.icon_is_in_the_project());
    assert_eq!(
        saving
            .store
            .stored()
            .unwrap()
            .resource("passes.vip")
            .unwrap()
            .id,
        "555"
    );
    assert_eq!(saving.context.store.take_notes().len(), 1);
    assert_eq!(
        saving.what_the_next_plan_creates_and_removes(),
        Vec::<String>::new()
    );
}

#[test]
fn a_stored_state_that_is_not_the_one_sent_leaves_the_files_and_rollout_yml_and_says_what_to_check()
{
    // The first attempt was carried out, and another writer saved after it. The entry holds the other
    // writer's state, so nobody can say whether this import's save was made, or made and overtaken.
    let mut saving = Saving::new();
    saving.store.script([Attempt::CarriedOutThenOvertaken(
        503,
        another_writers_state(),
    )]);

    let message = saving.save().unwrap_err();

    // Nothing is taken back: a state that was saved binds the labels the project has now.
    assert!(saving.yml_names_the_pass(), "{:?}", saving.dir.yml());
    assert!(saving.icon_is_in_the_project());
    assert!(!message.contains("Nothing was written"), "{message}");
    assert!(message.starts_with("cannot write state: "), "{message}");
    assert!(
        message.contains("Whether state for production was saved is not known: the request may have reached Roblox before it failed."),
        "{message}"
    );
    assert!(
        message.contains("rollout.yml was written and the files import downloaded are in the project; they were left there"),
        "{message}"
    );
    // The serial of what is stored is another writer's, so it does not say whether this save was made:
    // the message sends the person to what the state binds.
    assert!(
        message.contains("the state stored now is not the one this import sent, so its serial does not say whether this save was made. If it binds the items this import found, the save was made and nothing more is needed. If it does not, it was not made: "),
        "{message}"
    );
    assert!(
        !message.contains("if it shows serial 2 or later, the save was made"),
        "{message}"
    );
    // The stored state is the other writer's, untouched (it binds their pass and not this import's,
    // at the very serial this save was to make: the serial would have said "made"); and nothing is
    // said to have been made.
    let stored = saving.store.stored().unwrap();
    assert_eq!(stored.serial, 2);
    assert!(stored.resource("passes.other").is_some());
    assert!(stored.resource("passes.vip").is_none());
    assert!(saving.context.store.take_notes().is_empty());
}

#[test]
fn a_save_refused_on_the_first_attempt_is_still_a_refusal_and_everything_is_put_back() {
    // Another writer saved after import checked the state, and before it saved: the very first
    // attempt meets a version that moved, and nothing was carried out.
    let mut saving = Saving::new();
    saving.store.overtake(&another_writers_state());

    let message = saving.save().unwrap_err();

    assert_eq!(message, SAVED_SINCE_NOTHING_WRITTEN);
    assert_eq!(
        std::fs::read(saving.dir.path("rollout.yml")).unwrap(),
        saving.yml_before
    );
    assert!(!saving.dir.path("assets").exists());
    // The other writer's state is what is stored.
    assert!(
        saving
            .store
            .stored()
            .unwrap()
            .resource("passes.vip")
            .is_none()
    );
    assert!(saving.context.store.take_notes().is_empty());
}

#[test]
fn a_refusal_that_follows_only_rate_limits_is_still_a_refusal() {
    // A 429 is Roblox saying it did not do it. The retry meets the version another writer made, and
    // that is a refusal: everything is put back.
    let mut saving = Saving::new();
    saving
        .store
        .script([Attempt::OvertakenThenAnswered(429, another_writers_state())]);

    let message = saving.save().unwrap_err();

    assert_eq!(message, SAVED_SINCE_NOTHING_WRITTEN);
    assert_eq!(
        std::fs::read(saving.dir.path("rollout.yml")).unwrap(),
        saving.yml_before
    );
    assert!(!saving.dir.path("assets").exists());
}

#[test]
fn rate_limits_that_outlast_the_retries_after_a_server_error_leave_it_not_known() {
    // The first attempt got a 503, which says nothing of what became of it; the three after it got
    // 429, which on their own say "not done". The answer import gets is a 429.
    let mut saving = Saving::new();
    saving.store.script([
        Attempt::Answered(503),
        Attempt::Answered(429),
        Attempt::Answered(429),
        Attempt::Answered(429),
    ]);

    let message = saving.save().unwrap_err();

    assert!(message.contains("HTTP 429"), "{message}");
    assert!(
        message.contains("Whether state for production was saved is not known"),
        "{message}"
    );
    assert!(!message.contains("Nothing was written"), "{message}");
    assert!(saving.yml_names_the_pass());
    assert!(saving.icon_is_in_the_project());
    // The state is as it was: this attempt was not carried out, and the person is told what to check.
    assert_eq!(saving.store.stored().unwrap().serial, 1);
    assert!(
        message.contains("If it still shows serial 1, it was not made: "),
        "{message}"
    );
}

#[test]
fn a_server_error_on_every_attempt_leaves_it_not_known_as_it_did() {
    let mut saving = Saving::new();
    saving.store.script([
        Attempt::Answered(503),
        Attempt::Answered(500),
        Attempt::Answered(502),
        Attempt::Answered(504),
    ]);

    let message = saving.save().unwrap_err();

    assert!(
        message.contains("Whether state for production was saved is not known"),
        "{message}"
    );
    assert!(saving.yml_names_the_pass());
    assert!(saving.icon_is_in_the_project());
}

#[test]
fn a_refusal_of_the_key_on_the_first_attempt_is_still_a_refusal() {
    let mut saving = Saving::new();
    saving.store.script([Attempt::Answered(403)]);

    let message = saving.save().unwrap_err();

    assert!(
        message.ends_with(
            ". Nothing was written: rollout.yml and the downloaded files are as they were."
        ),
        "{message}"
    );
    assert_eq!(
        std::fs::read(saving.dir.path("rollout.yml")).unwrap(),
        saving.yml_before
    );
    assert!(!saving.dir.path("assets").exists());
}

#[test]
fn a_server_error_that_was_not_carried_out_and_a_retry_that_was_leaves_nothing_to_say() {
    // The first attempt failed before it wrote; the retry went through. An ordinary save.
    let mut saving = Saving::new();
    saving.store.script([Attempt::Answered(503)]);

    let saved = saving.save();

    assert_eq!(saved, Ok(()), "{saved:?}");
    assert!(saving.yml_names_the_pass());
    assert_eq!(saving.store.stored().unwrap().serial, 2);
    assert!(saving.context.store.take_notes().is_empty());
}

// ----------------------- what the advice says to do about the files import put in place (round 15)

fn a_save_that_may_have_been_made() -> rollout_state::StoreError {
    rollout_state::StoreError::Io("PATCH entries/state: HTTP 500: oops".to_owned())
}

#[test]
fn the_advice_names_each_file_this_import_put_in_place_and_does_not_say_to_overwrite_files() {
    let message = |files: &[&str]| {
        let files: Vec<String> = files.iter().map(|file| (*file).to_owned()).collect();
        crate::import::unknown_save_message(
            &a_save_that_may_have_been_made(),
            "production",
            &crate::import::LeftInPlace {
                yml_written: true,
                files: &files,
            },
            (Some(3), 4),
        )
    };
    let none = message(&[]);
    assert!(
        none.ends_with(
            "Check rollout state show --env production: if it shows serial 4 or later, the save was made and nothing more is needed. If it still shows serial 3, it was not made: run rollout import --env production again."
        ),
        "{none}"
    );
    let one = message(&["assets/passes/vip/icon.png"]);
    assert!(
        one.ends_with(
            "If it still shows serial 3, it was not made: remove the file this import put in place (assets/passes/vip/icon.png), which import would skip, then run rollout import --env production again, which downloads and records it."
        ),
        "{one}"
    );
    let two = message(&[
        "assets/passes/vip/icon.png",
        "assets/products/coins/icon.png",
    ]);
    assert!(
        two.ends_with(
            "If it still shows serial 3, it was not made: remove the files this import put in place (assets/passes/vip/icon.png, assets/products/coins/icon.png), which import would skip, then run rollout import --env production again, which downloads and records them."
        ),
        "{two}"
    );
    for text in [&none, &one, &two] {
        assert!(!text.contains("--overwrite-files"), "{text}");
    }
}

#[test]
fn a_file_import_did_not_put_in_place_is_not_in_the_advice() {
    // A file the project already has under another name is not written at all: nothing is there for
    // the person to remove, and removing the project's own file would be wrong.
    let mut saving = Saving::new();
    saving.result.files.push(rollout_engine::ImportedFile {
        address: "passes.vip".to_owned(),
        property: "banner".to_owned(),
        path: "assets/mine/banner.png".to_owned(),
        sha256: "def".to_owned(),
        remote_id: "124".to_owned(),
        lossy: false,
        bytes: 1,
        staged: false,
    });
    saving.store.script([
        Attempt::Answered(503),
        Attempt::Answered(500),
        Attempt::Answered(502),
        Attempt::Answered(504),
    ]);

    let message = saving.save().unwrap_err();

    assert!(
        message.contains("remove the file this import put in place (assets/passes/vip/icon.png), which import would skip"),
        "{message}"
    );
    assert!(!message.contains("assets/mine/banner.png"), "{message}");
}
