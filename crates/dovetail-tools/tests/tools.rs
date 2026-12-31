//! Tool and socket wire tests.

use dovetail_api::effort::CriterionId;
use dovetail_api::inbox::InboxKind;
use dovetail_api::model::ReasoningEffort;
use dovetail_api::task::{PLevel, TaskStatus};
use dovetail_tools::coordination::{ClaimCriterion, CoordinationTool, Report, ReportState};
use dovetail_tools::project::{ProjectTool, StartSlice};
use dovetail_tools::report::{AskUser, ReportTool};
use dovetail_tools::socket::{SocketRequest, SocketRequestBody};
use dovetail_tools::task::{BucketFilter, TaskTool};
use dovetail_tools::{Role, TOOLS, Tool, ToolError, deprecated_alias, deprecation_note, tool_spec};
use serde::{Serialize, de::DeserializeOwned};
use serde_json::json;

fn roundtrip<T: Serialize + DeserializeOwned + PartialEq + std::fmt::Debug>(value: &T) {
    let text = serde_json::to_string(value).expect("serialises");
    let back: T = serde_json::from_str(&text).expect("deserialises");
    assert_eq!(&back, value, "changed in transit: {text}");
}

/// ADR 0016: each renamed tool still parses by its old name, as the new tool, and `SocketRequest`
/// deserializes the nested `Tool` shape.
#[test]
fn old_tool_names_parse_as_the_new_tools() {
    let renamed: Vec<_> = TOOLS.iter().filter(|t| t.old_name.is_some()).collect();
    assert_eq!(renamed.len(), 11);
    for spec in renamed {
        let old = spec.old_name.unwrap_or_default();
        assert!(
            spec.name.starts_with(spec.suite.as_str()),
            "{} lacks its prefix",
            spec.name
        );
        assert_eq!(tool_spec(old), Some(spec));
        assert_eq!(deprecated_alias(old), Some(spec));
        assert_eq!(deprecated_alias(spec.name), None);
        assert!(deprecation_note(spec).contains(&format!("call `{}` instead", spec.name)));
    }
    let new = Tool::parse("tasks_list", json!({})).expect("new name");
    assert_eq!(Tool::parse("list_tasks", json!({})), Ok(new.clone()));
    // Nested `Tool` on the socket wire (`{"task": {"list": {}}}`), no `called_as`.
    let line = json!({"id": 1, "body": {"kind": "tool_call", "agent": "a", "tool_use_id": null,
        "call": {"task": {"list": {}}}}});
    let request: SocketRequest = serde_json::from_value(line).expect("nested wire call parses");
    assert!(matches!(
        request.body,
        SocketRequestBody::ToolCall { call, called_as: None, .. } if call == new
    ));
}

#[test]
fn an_old_blocking_ask_user_and_inbox_payload_still_parse() {
    // `core_ask_user` never blocks (ADR 0007): an old caller's `blocking` is ignored, not refused.
    let tool = Tool::parse(
        "core_ask_user",
        json!({"question": "Which port?", "blocking": true}),
    );
    assert_eq!(
        tool,
        Ok(Tool::Report(ReportTool::AskUser(AskUser {
            options: Vec::new(),
            questions: Vec::new(),
            title: None,
            question: "Which port?".into()
        })))
    );
    // Inbox rows stored before the change carry the field too.
    let kind: InboxKind =
        serde_json::from_value(json!({"question": {"text": "Which port?", "blocking": true}}))
            .expect("old payload parses");
    assert_eq!(
        kind,
        InboxKind::Question {
            text: "Which port?".into()
        }
    );
}

/// The arguments as an agent writes them from the schemas of a round and of an added option.
#[test]
fn a_round_of_questions_and_an_added_option_parse() {
    let round = json!({"title": "Tags", "questions": [
        {"title": "How many?", "question": "One tag or several?",
         "options": [{"label": "One", "why": "simplest"}]},
        {"title": "Where?", "question": "Where do they show?"}]});
    let ask = Tool::parse("core_ask_user", round).expect("a round");
    assert_eq!(ask.validate(Role::Coordinator), Ok(()));
    let both = json!({"question": "?", "questions": [{"question": "?"}]});
    let both = Tool::parse("core_ask_user", both).expect("parses");
    assert!(both.validate(Role::Coordinator).is_err());
    let add = json!({"question": 12, "label": "Two", "why": "enough", "mark": "yours"});
    let add = Tool::parse("core_add_option", add).expect("an option");
    assert_eq!(add.validate(Role::Slice), Ok(()));
    Tool::parse("core_withdraw_question", json!({"question": 12})).expect("a withdrawal");
}

#[test]
fn update_task_tells_an_absent_priority_from_a_null_one_and_survives_the_socket() {
    let parse = |args| match Tool::parse("tasks_update", args) {
        Ok(Tool::Task(TaskTool::Update(u))) => u,
        other => panic!("{other:?}"),
    };
    let absent = parse(json!({"id": 1, "status": "done"}));
    assert_eq!(absent.p_level, None);
    let cleared = parse(json!({"id": 1, "p_level": null}));
    assert_eq!(cleared.p_level, Some(None));
    let set = parse(json!({"id": 1, "p_level": "P1", "bucket": "unsorted"}));
    assert_eq!(set.p_level, Some(Some(PLevel::P1)));
    assert_eq!(set.bucket, Some(BucketFilter::Unsorted));
    assert_eq!(set.new_bucket(), Some(None));
    for u in [absent, cleared, set] {
        roundtrip(&Tool::Task(TaskTool::Update(u)));
    }

    let refused = |args| {
        Tool::parse("tasks_update", args)
            .expect("parses")
            .validate(Role::Coordinator)
    };
    assert_eq!(refused(json!({"id": 1, "bucket": "now"})), Ok(()));
    assert_eq!(
        refused(json!({"id": 1, "status": "archived"})),
        Err(ToolError::UpdateToArchived)
    );
    assert_eq!(refused(json!({"id": 1})), Err(ToolError::NothingToUpdate));
    assert_eq!(
        refused(json!({"id": 1, "title": " "})),
        Err(ToolError::Empty("title"))
    );
}

/// ADR 0022: a slice's report parses from MCP arguments, survives the socket, and is refused
/// from any role but a slice.
#[test]
fn a_report_parses_roundtrips_and_is_for_slices_only() {
    let parsed = Tool::parse(
        "coordination_report",
        json!({"state": "done", "summary": "PR open, tests pass", "pr": 41}),
    )
    .unwrap();
    let report = Tool::Coordination(CoordinationTool::Report(Report {
        state: ReportState::Done,
        summary: "PR open, tests pass".into(),
        pr: Some(41),
    }));
    assert_eq!(parsed, report);
    roundtrip(&report);
    assert_eq!(report.validate(Role::Slice), Ok(()));
    assert_eq!(
        report.validate(Role::Coordinator),
        Err(ToolError::ReportFromNonSlice)
    );
    let no_pr = Tool::parse(
        "coordination_report",
        json!({"state": "blocked", "summary": "need the schema"}),
    )
    .unwrap();
    assert_eq!(no_pr.validate(Role::Slice), Ok(()));
    let empty = Tool::parse(
        "coordination_report",
        json!({"state": "progress", "summary": "  "}),
    )
    .unwrap();
    assert_eq!(
        empty.validate(Role::Slice),
        Err(ToolError::Empty("summary"))
    );
}

/// Decided 2026-11-16: `coordination_claim_criterion` parses, survives the socket, and is for
/// slices and the coordinator only, with evidence.
#[test]
fn a_criterion_claim_is_for_slices_and_the_coordinator_with_evidence() {
    let parsed = Tool::parse(
        "coordination_claim_criterion",
        json!({"criterion": 3, "evidence": "PR #41, test guest_pays"}),
    )
    .unwrap();
    let claim = Tool::Coordination(CoordinationTool::ClaimCriterion(ClaimCriterion {
        title: None,
        criterion: CriterionId(3),
        evidence: "PR #41, test guest_pays".into(),
    }));
    assert_eq!(parsed, claim);
    roundtrip(&claim);
    assert_eq!(claim.validate(Role::Slice), Ok(()));
    assert_eq!(claim.validate(Role::Coordinator), Ok(()));
    for role in [Role::SideChat, Role::Ask] {
        assert_eq!(claim.validate(role), Err(ToolError::ClaimFromOtherRole));
    }
    let empty = Tool::parse(
        "coordination_claim_criterion",
        json!({"criterion": 3, "evidence": " "}),
    )
    .unwrap();
    assert_eq!(
        empty.validate(Role::Slice),
        Err(ToolError::Empty("evidence"))
    );
    let zero = Tool::parse(
        "coordination_claim_criterion",
        json!({"criterion": 0, "evidence": "x"}),
    )
    .unwrap();
    assert_eq!(zero.validate(Role::Slice), Err(ToolError::NotACriterionId));
}

/// Task #60: the propose tools are in the Tasks and Efforts suites only, and need a reason.
#[test]
fn propose_tools_are_gated_by_suite_and_need_their_text() {
    use dovetail_tools::Tool as T;
    for name in [
        "tasks_propose_done",
        "efforts_propose_close",
        "efforts_propose_plan",
    ] {
        assert!(
            T::allowed(name, Role::Coordinator.default_suites()),
            "{name}"
        );
        assert!(
            T::allowed(name, Role::EffortLead.default_suites()),
            "{name}"
        );
        for role in [Role::Slice, Role::SideChat, Role::Ask, Role::Home] {
            assert!(!T::allowed(name, role.default_suites()), "{name} {role:?}");
        }
    }
    let done = Tool::parse(
        "tasks_propose_done",
        json!({"task": 4, "evidence": "PR #9"}),
    )
    .unwrap();
    assert_eq!(done.name(), "tasks_propose_done");
    assert_eq!(done.validate(Role::Coordinator), Ok(()));
    let empty = Tool::parse("tasks_propose_done", json!({"task": 4, "evidence": " "})).unwrap();
    assert_eq!(
        empty.validate(Role::Coordinator),
        Err(ToolError::Empty("evidence"))
    );
    let close = Tool::parse("efforts_propose_close", json!({"effort": 2, "why": " "})).unwrap();
    assert_eq!(
        close.validate(Role::Coordinator),
        Err(ToolError::Empty("why"))
    );
}

/// ADR 0024: `review` is a status with its own name on the wire, and an agent's `tasks_update`
/// cannot set any status.
#[test]
fn review_is_a_status_and_agents_cannot_set_status() {
    assert_eq!(
        serde_json::to_value(TaskStatus::Review).unwrap(),
        json!("review")
    );
    roundtrip(&TaskStatus::Review);
    for (status, refusal) in [
        ("done", ToolError::StatusIsSetByDovetail),
        ("review", ToolError::StatusIsSetByDovetail),
        ("archived", ToolError::UpdateToArchived),
    ] {
        let call = Tool::parse("tasks_update", json!({"id": 1, "status": status})).unwrap();
        assert_eq!(call.validate(Role::Coordinator), Err(refusal), "{status}");
    }
    let other = Tool::parse("tasks_update", json!({"id": 1, "title": "renamed"})).unwrap();
    assert_eq!(other.validate(Role::Coordinator), Ok(()));
}

#[test]
fn start_slice_takes_an_optional_model_and_an_optional_effort() {
    let base = json!({"task": 3, "name": "x", "brief": "go"});
    // Left out: nothing changes for old callers.
    let plain = Tool::parse("project_start_slice", base.clone()).expect("parses");
    assert!(matches!(
        &plain,
        Tool::Project(ProjectTool::StartSlice(StartSlice {
            model: None,
            effort: None,
            ..
        }))
    ));
    assert_eq!(plain.validate(Role::Coordinator), Ok(()));
    // Given: an alias and a level.
    let mut args = base.clone();
    args["model"] = json!("haiku");
    args["effort"] = json!("low");
    let chosen = Tool::parse("project_start_slice", args).expect("parses");
    match &chosen {
        Tool::Project(ProjectTool::StartSlice(s)) => {
            assert_eq!(s.model.as_deref(), Some("haiku"));
            assert_eq!(s.effort, Some(ReasoningEffort::Low));
        }
        other => panic!("{other:?}"),
    }
    assert_eq!(chosen.validate(Role::Coordinator), Ok(()));
    // An unknown level is refused when parsed; an effort alone is fine (the model defaults).
    let mut bad = base.clone();
    bad["model"] = json!("haiku");
    bad["effort"] = json!("bogus");
    assert!(Tool::parse("project_start_slice", bad).is_err());
    let mut alone = base;
    alone["effort"] = json!("low");
    let alone = Tool::parse("project_start_slice", alone).expect("parses");
    assert_eq!(alone.validate(Role::Coordinator), Ok(()));
}

#[test]
fn start_slice_takes_an_optional_driver() {
    use dovetail_api::model::DriverKind;

    let base = json!({"task": 3, "name": "x", "brief": "go"});
    let without = Tool::parse("project_start_slice", base.clone()).expect("parses");
    assert!(matches!(
        &without,
        Tool::Project(ProjectTool::StartSlice(StartSlice { driver: None, .. }))
    ));
    let wire = serde_json::to_value(&without).unwrap();
    assert!(wire["project"]["start_slice"].get("driver").is_none());
    roundtrip(&without);

    let mut with_agy = base;
    with_agy["driver"] = json!("agy");
    with_agy["model"] = json!("gemini-3.8-flash");
    let with = Tool::parse("project_start_slice", with_agy).expect("parses");
    assert!(matches!(
        &with,
        Tool::Project(ProjectTool::StartSlice(StartSlice {
            driver: Some(DriverKind::Agy),
            ..
        }))
    ));
    assert_eq!(with.validate(Role::Coordinator), Ok(()));
    roundtrip(&with);
}

#[test]
fn efforts_tools_parse_roundtrip_validate_and_gate_by_role() {
    use dovetail_api::effort::{EffortId, EffortKind};
    use dovetail_tools::Suite;
    use dovetail_tools::effort::{
        AddCriterion, CreateEffort, EffortTool, ListEfforts, RemoveCriterion, SetWhereWasI,
        UpdateCriterion, UpdateEffort,
    };

    // Suite gating: Coordinator and EffortLead get Suite::Efforts; Slice, SideChat, Ask do not.
    assert!(Role::Coordinator.default_suites().contains(&Suite::Efforts));
    assert!(Role::EffortLead.default_suites().contains(&Suite::Efforts));
    for role in [Role::Slice, Role::SideChat, Role::Ask] {
        assert!(!role.default_suites().contains(&Suite::Efforts), "{role:?}");
    }
    for name in [
        "efforts_list",
        "efforts_create",
        "efforts_update",
        "efforts_add_criterion",
        "efforts_update_criterion",
        "efforts_remove_criterion",
        "efforts_set_where_was_i",
        "efforts_propose_close",
    ] {
        assert!(
            Tool::allowed(name, Role::Coordinator.default_suites()),
            "{name}"
        );
        assert!(
            Tool::allowed(name, Role::EffortLead.default_suites()),
            "{name}"
        );
        assert!(!Tool::allowed(name, Role::Slice.default_suites()), "{name}");
        assert!(
            !Tool::allowed(name, Role::SideChat.default_suites()),
            "{name}"
        );
    }

    let cases = vec![
        (
            "efforts_list",
            json!({}),
            Tool::Effort(EffortTool::List(ListEfforts {
                include_closed: false,
            })),
        ),
        (
            "efforts_list",
            json!({"include_closed": true}),
            Tool::Effort(EffortTool::List(ListEfforts {
                include_closed: true,
            })),
        ),
        (
            "efforts_create",
            json!({"name": "Guest Checkout", "kind": "feature", "question_or_goal": "Pay without account"}),
            Tool::Effort(EffortTool::Create(CreateEffort {
                name: "Guest Checkout".into(),
                kind: EffortKind::Feature,
                question_or_goal: "Pay without account".into(),
            })),
        ),
        (
            "efforts_update",
            json!({"id": 2, "name": "Guest Pay", "kind": "experiment"}),
            Tool::Effort(EffortTool::Update(UpdateEffort {
                id: EffortId(2),
                name: Some("Guest Pay".into()),
                kind: Some(EffortKind::Experiment),
                question_or_goal: None,
            })),
        ),
        (
            "efforts_add_criterion",
            json!({"effort": 2, "text": "works end to end"}),
            Tool::Effort(EffortTool::AddCriterion(AddCriterion {
                effort: EffortId(2),
                text: "works end to end".into(),
            })),
        ),
        (
            "efforts_update_criterion",
            json!({"id": 5, "text": "works end to end with email"}),
            Tool::Effort(EffortTool::UpdateCriterion(UpdateCriterion {
                id: CriterionId(5),
                text: "works end to end with email".into(),
            })),
        ),
        (
            "efforts_remove_criterion",
            json!({"id": 5}),
            Tool::Effort(EffortTool::RemoveCriterion(RemoveCriterion {
                id: CriterionId(5),
            })),
        ),
        (
            "efforts_propose_close",
            json!({"effort": 2, "why": "all met", "reopen": true}),
            Tool::Effort(EffortTool::ProposeClose(
                dovetail_tools::effort::ProposeClose {
                    title: None,
                    effort: EffortId(2),
                    why: "all met".into(),
                    reopen: true,
                },
            )),
        ),
        (
            "efforts_set_where_was_i",
            json!({"effort": 2, "last_done": "API merged", "waits_on_you": ""}),
            Tool::Effort(EffortTool::SetWhereWasI(SetWhereWasI {
                effort: EffortId(2),
                last_done: Some("API merged".into()),
                waits_on_you: Some(String::new()),
                next_step: None,
            })),
        ),
    ];
    for (name, args, expected) in cases {
        let parsed = Tool::parse(name, args).expect(name);
        assert_eq!(parsed, expected, "{name}");
        assert_eq!(parsed.name(), name);
        assert_eq!(parsed.validate(Role::Coordinator), Ok(()), "{name}");
        roundtrip(&parsed);
    }

    // Validation errors.
    assert_eq!(
        Tool::parse("efforts_create", json!({"name": " ", "kind": "fix"}))
            .unwrap()
            .validate(Role::Coordinator),
        Err(ToolError::Empty("name"))
    );
    assert_eq!(
        Tool::parse("efforts_update", json!({"id": 2}))
            .unwrap()
            .validate(Role::Coordinator),
        Err(ToolError::NothingToUpdateEffort)
    );
    assert_eq!(
        Tool::parse("efforts_update", json!({"id": 0, "name": "x"}))
            .unwrap()
            .validate(Role::Coordinator),
        Err(ToolError::NotAnEffortId("id"))
    );
    assert_eq!(
        Tool::parse("efforts_update_criterion", json!({"id": 0, "text": "x"}))
            .unwrap()
            .validate(Role::Coordinator),
        Err(ToolError::NotACriterionId)
    );
    assert_eq!(
        Tool::parse("efforts_remove_criterion", json!({"id": 0}))
            .unwrap()
            .validate(Role::Coordinator),
        Err(ToolError::NotACriterionId)
    );
    assert_eq!(
        Tool::parse("efforts_set_where_was_i", json!({"effort": 2}))
            .unwrap()
            .validate(Role::Coordinator),
        Err(ToolError::NothingToUpdateWhereWasI)
    );
}

#[test]
fn tasks_and_canvas_tools_parse_effort_criterion_and_card_ops() {
    use dovetail_api::canvas::{BlockId, CardId};
    use dovetail_api::effort::EffortId;
    use dovetail_tools::canvas::{CanvasMoveCard, CanvasRemoveCard, CanvasTool};

    // tasks_create with effort and criterion.
    let created = Tool::parse(
        "tasks_create",
        json!({"title": "Ship it", "effort": 2, "criterion": 4}),
    )
    .unwrap();
    assert_eq!(created.validate(Role::Coordinator), Ok(()));
    roundtrip(&created);

    // tasks_update distinguishes absent criterion from null criterion.
    let parse_update = |args| match Tool::parse("tasks_update", args).unwrap() {
        Tool::Task(TaskTool::Update(u)) => u,
        other => panic!("{other:?}"),
    };
    let absent = parse_update(json!({"id": 1, "effort": 2}));
    assert_eq!(absent.effort, Some(EffortId(2)));
    assert_eq!(absent.criterion, None);
    let cleared = parse_update(json!({"id": 1, "criterion": null}));
    assert_eq!(cleared.criterion, Some(None));
    let set = parse_update(json!({"id": 1, "effort": 2, "criterion": 7}));
    assert_eq!(set.criterion, Some(Some(CriterionId(7))));
    for u in [absent, cleared, set] {
        let wrapped = Tool::Task(TaskTool::Update(u));
        assert_eq!(wrapped.validate(Role::Coordinator), Ok(()));
        roundtrip(&wrapped);
    }

    // canvas_remove_card and canvas_move_card.
    let remove = Tool::parse("canvas_remove_card", json!({"id": 9})).unwrap();
    assert_eq!(
        remove,
        Tool::Canvas(CanvasTool::RemoveCard(CanvasRemoveCard { id: CardId(9) }))
    );
    assert_eq!(remove.validate(Role::Coordinator), Ok(()));
    roundtrip(&remove);

    let mv = Tool::parse(
        "canvas_move_card",
        json!({"id": 9, "effort": 3, "block": 4}),
    )
    .unwrap();
    assert_eq!(
        mv,
        Tool::Canvas(CanvasTool::MoveCard(CanvasMoveCard {
            id: CardId(9),
            effort: EffortId(3),
            block: Some(BlockId(4)),
        }))
    );
    assert_eq!(mv.validate(Role::Coordinator), Ok(()));
    roundtrip(&mv);

    let mv_incoming = Tool::parse("canvas_move_card", json!({"id": 9, "effort": 3})).unwrap();
    assert_eq!(
        mv_incoming,
        Tool::Canvas(CanvasTool::MoveCard(CanvasMoveCard {
            id: CardId(9),
            effort: EffortId(3),
            block: None,
        }))
    );
    assert_eq!(mv_incoming.validate(Role::Coordinator), Ok(()));

    assert_eq!(
        Tool::parse("canvas_remove_card", json!({"id": 0}))
            .unwrap()
            .validate(Role::Coordinator),
        Err(ToolError::NotACardId("id"))
    );
    assert_eq!(
        Tool::parse("canvas_move_card", json!({"id": 1, "effort": 0}))
            .unwrap()
            .validate(Role::Coordinator),
        Err(ToolError::NotAnEffortId("effort"))
    );
    assert_eq!(
        Tool::parse(
            "canvas_move_card",
            json!({"id": 1, "effort": 2, "block": 0})
        )
        .unwrap()
        .validate(Role::Coordinator),
        Err(ToolError::NotABlockId("block"))
    );
}

#[test]
fn home_role_and_suite_gate_home_tools_and_roundtrip() {
    use dovetail_api::tracking::project::ProjectKind;
    use dovetail_tools::Suite;
    use dovetail_tools::home::{
        CreateProject, HomeTool, ListProjects, OpenProject, ProjectSummary,
    };

    assert_eq!(Role::Home.as_str(), "home");
    assert_eq!(Role::from_env_value("home"), Role::Home);
    assert_eq!(Suite::Home.as_str(), "home");
    assert_eq!(Suite::from_name("home"), Some(Suite::Home));
    assert_eq!(
        Role::Home.default_suites(),
        &[Suite::Core, Suite::Home, Suite::Config]
    );

    // Home gets core, home and config tools only.
    let home_suites = Role::Home.default_suites();
    for allowed in [
        "core_ask_user",
        "core_report_status",
        "core_log_decision",
        "home_list_projects",
        "home_project_summary",
        "home_open_project",
        "home_create_project",
    ] {
        assert!(Tool::allowed(allowed, home_suites), "{allowed}");
    }
    for denied in [
        "tasks_create",
        "tasks_list",
        "efforts_list",
        "project_start_slice",
        "project_add",
        "coordination_report",
        "research_start_round",
        "canvas_add_block",
        "design_declare_variants",
    ] {
        assert!(!Tool::allowed(denied, home_suites), "{denied}");
    }

    // Non-home roles never get home_* tools.
    for role in [
        Role::Coordinator,
        Role::EffortLead,
        Role::Slice,
        Role::SideChat,
        Role::Ask,
    ] {
        for tool in [
            "home_list_projects",
            "home_project_summary",
            "home_open_project",
            "home_create_project",
        ] {
            assert!(
                !Tool::allowed(tool, role.default_suites()),
                "{role:?} should not get {tool}"
            );
        }
    }

    // Parse, validate, and wire-roundtrip all 4 tools.
    let list = Tool::parse("home_list_projects", json!({})).unwrap();
    assert_eq!(list, Tool::Home(HomeTool::ListProjects(ListProjects {})));
    assert_eq!(list.validate(Role::Home), Ok(()));
    roundtrip(&list);

    let summary = Tool::parse("home_project_summary", json!({"project": "alpha"})).unwrap();
    assert_eq!(
        summary,
        Tool::Home(HomeTool::ProjectSummary(ProjectSummary {
            project: "alpha".into(),
        }))
    );
    assert_eq!(summary.validate(Role::Home), Ok(()));
    roundtrip(&summary);

    let open = Tool::parse(
        "home_open_project",
        json!({"id": "alpha", "prompt": "check CI"}),
    )
    .unwrap();
    assert_eq!(
        open,
        Tool::Home(HomeTool::OpenProject(OpenProject {
            id: "alpha".into(),
            prompt: Some("check CI".into()),
        }))
    );
    assert_eq!(open.validate(Role::Home), Ok(()));
    roundtrip(&open);

    let create = Tool::parse(
        "home_create_project",
        json!({"name": "New App", "kind": "code", "path": "/tmp/new-app"}),
    )
    .unwrap();
    assert_eq!(
        create,
        Tool::Home(HomeTool::CreateProject(CreateProject {
            name: "New App".into(),
            kind: ProjectKind::Code,
            path: Some("/tmp/new-app".into()),
        }))
    );
    assert_eq!(create.validate(Role::Home), Ok(()));
    roundtrip(&create);

    // Validation rejects empty required fields.
    assert_eq!(
        Tool::parse("home_project_summary", json!({"project": "  "}))
            .unwrap()
            .validate(Role::Home),
        Err(ToolError::Empty("project"))
    );
    assert_eq!(
        Tool::parse("home_open_project", json!({"id": ""}))
            .unwrap()
            .validate(Role::Home),
        Err(ToolError::Empty("id"))
    );
    assert_eq!(
        Tool::parse(
            "home_create_project",
            json!({"name": " ", "kind": "research"})
        )
        .unwrap()
        .validate(Role::Home),
        Err(ToolError::Empty("name"))
    );
}

/// Task #59: `config_propose` goes to coordinators, effort leads and Home, never to slices or
/// side chats; it parses, and needs a reason and at least one keyed change.
#[test]
fn config_propose_is_for_the_leading_roles_only() {
    use dovetail_tools::Suite;
    use dovetail_tools::config::{ConfigChange, ConfigTool, ProposeConfig};

    for role in [Role::Coordinator, Role::EffortLead, Role::Home] {
        assert!(
            Tool::allowed("config_propose", role.default_suites()),
            "{role:?}"
        );
    }
    for role in [Role::Slice, Role::SideChat, Role::Ask] {
        assert!(
            !Tool::allowed("config_propose", role.default_suites()),
            "{role:?}"
        );
    }
    assert_eq!(Suite::from_name("config"), Some(Suite::Config));

    let call = Tool::parse(
        "config_propose",
        json!({"changes": [{"key": "memory.slice_gb", "value": 4}], "why": "big builds"}),
    )
    .unwrap();
    assert_eq!(
        call,
        Tool::Config(ConfigTool::Propose(ProposeConfig {
            file: Default::default(),
            prompts: Vec::new(),
            title: None,
            changes: vec![ConfigChange {
                key: "memory.slice_gb".into(),
                value: json!(4),
            }],
            why: "big builds".into(),
        }))
    );
    assert!(call.validate(Role::Coordinator).is_ok());
    let bad = |args| {
        Tool::parse("config_propose", args)
            .unwrap()
            .validate(Role::Coordinator)
            .is_err()
    };
    assert!(bad(json!({"changes": [], "why": "x"})));
    assert!(bad(
        json!({"changes": [{"key": " ", "value": 1}], "why": "x"})
    ));
    assert!(bad(
        json!({"changes": [{"key": "max_slices", "value": 1}], "why": " "})
    ));
}
