//! MCP `tools/list` definitions and JSON input schemas for Dovetail's tools.

use dovetail_api::area::NOTES_MAX;
use dovetail_api::effort::{MAX_PLANNED_JOBS, PLAN_MAX};
use dovetail_tools::{Suite, ToolSpec, tools_in};
use serde_json::{Value, json};

/// The `tools/list` entries of `suites`: each tool in table order, then, for one release, each
/// renamed tool's old name with an open schema and a description naming the new tool.
pub(super) fn tools_list(suites: &[Suite]) -> Vec<Value> {
    let defs = tool_defs();
    let current = tools_in(suites).filter_map(|spec| {
        let def = defs.iter().find(|d| d.name == spec.name)?;
        Some(json!({
            "name": def.name,
            "description": def.description,
            "inputSchema": (def.schema)(),
        }))
    });
    let old = tools_in(suites).filter_map(|spec: &ToolSpec| {
        let old = spec.old_name?;
        Some(json!({
            "name": old,
            "description": format!(
                "Deprecated: the old name of `{}`, kept for conversations from before the \
                 rename. Call `{}` instead; it takes the same arguments.",
                spec.name, spec.name
            ),
            "inputSchema": {"type": "object"},
        }))
    });
    current.chain(old).collect()
}

/// The `title` every tool that raises a Needs you item takes (task #69): the short gist the
/// overview lists, so the user knows at a glance what each item is about.
fn title_property() -> Value {
    json!({"type": "string", "maxLength": 80, "description": "What the user is asked, as a gist of about 60 characters, read first in Needs you: \"Merge the auth refactor?\", \"Allow slice parser on #12\"."})
}

/// The answers `core_ask_user` offers on a question.
fn options_property() -> Value {
    json!({"type": "array", "description": "The answers to pick from, your recommendation first. The user can also answer in their own words.", "items": {
        "type": "object", "properties": {
            "label": {"type": "string", "description": "The answer, in a few words."},
            "why": {"type": "string", "description": "One line on why, or what it means."}
        }, "required": ["label", "why"]}})
}

/// The files an area looks after.
fn paths_property() -> Value {
    json!({"type": "array", "description": "The files it looks after.", "items": {
        "type": "object", "properties": {
            "path": {"type": "string", "description": "A folder or glob, relative to the repo."},
            "repo": {"type": "string", "description": "The repo, by name. Needed when the project has several."}
        }, "required": ["path"]}})
}

struct ToolDef {
    name: &'static str,
    description: &'static str,
    schema: fn() -> Value,
}

fn tool_defs() -> Vec<ToolDef> {
    vec![
        ToolDef {
            name: "core_ask_user",
            description: "Put a question to the user through Dovetail; your role says when to \
                ask this way. Where there is a choice, give `options`, each a short label and \
                one line of why, your recommendation first; questions that can be decided now \
                go together as one round in `questions`. The call returns at once with each \
                question's number; the answers arrive later as a new message, each an option's \
                label or the user's own words. Keep working on anything that does not depend on \
                them, or end your turn if nothing is left. A question stays open until the user \
                answers or dismisses it, whatever else they write: take it back with \
                `core_withdraw_question` once it is settled or no longer matters. Make each \
                question self-contained. \
                Each question has a `title`: the gist the user reads first in Needs you, about \
                60 characters.",
            schema: || {
                let mut title = title_property();
                title["description"] = json!(format!(
                    "{} Give it with `question`; in a round each of `questions` has its own.",
                    title["description"].as_str().unwrap_or_default()
                ));
                json!({"type": "object", "properties": {
                    "title": title,
                    "question": {"type": "string", "description": "One question, self-contained. Leave it out for a round."},
                    "options": options_property(),
                    "questions": {"type": "array", "description": "A round: several questions at once, instead of `question` and `options`.", "items": {
                        "type": "object", "properties": {
                            "title": title_property(),
                            "question": {"type": "string", "description": "The question, self-contained."},
                            "options": options_property()
                        }, "required": ["title", "question"]}}
                }})
            },
        },
        ToolDef {
            name: "core_add_option",
            description: "Add an answer to a question of yours that is still open, when talking \
                about it brought one up: the user's own idea, or one more of yours. The user \
                picks it on the question like the others. The question stays open.",
            schema: || {
                json!({"type": "object", "properties": {
                    "question": {"type": "integer", "description": "The question's number, as `core_ask_user` returned it."},
                    "label": {"type": "string", "description": "The answer, in a few words."},
                    "why": {"type": "string", "description": "One line on why, or what it means."},
                    "mark": {"type": "string", "enum": ["new", "yours"], "description": "`yours` for the user's own idea, `new` for another of yours."}
                }, "required": ["question", "label", "why", "mark"]})
            },
        },
        ToolDef {
            name: "core_withdraw_question",
            description: "Take back a question of yours that is still open, when the chat \
                settled it or it no longer matters, so old questions do not pile up. The user \
                is not asked; it just leaves Needs you.",
            schema: || {
                json!({"type": "object", "properties": {
                    "question": {"type": "integer", "description": "The question's number, as `core_ask_user` returned it."}
                }, "required": ["question"]})
            },
        },
        ToolDef {
            name: "core_report_status",
            description: "Set your one-line status, shown next to you in Dovetail's task tree. \
                Call it when you start, when your focus changes, and when you finish. Plain \
                words, present tense, at most 120 characters (longer text is cut).",
            schema: || {
                json!({"type": "object", "properties": {
                    "status": {"type": "string", "maxLength": 120, "description": "One line, 120 characters at most."}
                }, "required": ["status"]})
            },
        },
        ToolDef {
            name: "tasks_create",
            description: "Create a task in the user's task list. Use it to file work you have \
                split out of the feature, or follow-ups you notice, instead of only mentioning \
                them in chat. The task lands in Unsorted (or the bucket you give), flagged as \
                coordinator-created until the user has seen it; it never goes straight into \
                Now. Optionally assign it to an `effort` (defaults to the session's effort or \
                Unsorted) and a `criterion` of that effort. Returns the new task's id; pass that \
                id to `project_start_slice` or `core_log_decision`.",
            schema: || {
                json!({"type": "object", "properties": {
                    "title": {"type": "string", "description": "Short title, 6 words at most."},
                    "notes": {"type": "string", "description": "Context, acceptance criteria, links."},
                    "p_level": {"type": "string", "enum": ["P0", "P1", "P2", "P3"], "description": "Priority, P0 highest. Omit if unsure."},
                    "bucket": {"type": "string", "enum": ["next", "later"], "description": "Omit to land in Unsorted. Never Now: the user decides what is current."},
                    "follow_up_of": {"type": "integer", "description": "Id of the task this follows up."},
                    "related": {"type": "array", "items": {"type": "integer"}, "description": "Ids of related tasks."},
                    "effort": {"type": "integer", "description": "Effort id; omit to use the session's effort or Unsorted."},
                    "criterion": {"type": "integer", "description": "Acceptance criterion id belonging to `effort`."}
                }, "required": ["title"]})
            },
        },
        ToolDef {
            name: "core_log_decision",
            description: "Record a decision in the task's decision log, so it outlives this \
                conversation. Use it when you or the user settle a design choice, scope cut or \
                approach, in one line, with the reason and the alternatives that lost. Entries \
                are append-only; to change an earlier decision, log a new one that supersedes \
                it. Slices log on their own task by default; the coordinator must name `task`.",
            schema: || {
                json!({"type": "object", "properties": {
                    "task": {"type": "integer", "description": "Task id. Required for the coordinator; slices default to their own task."},
                    "decision": {"type": "string", "description": "The decision, one line."},
                    "why": {"type": "string", "description": "The reason."},
                    "alternatives": {"type": "array", "description": "Options considered and rejected.", "items": {
                        "type": "object", "properties": {
                            "option": {"type": "string"},
                            "why_not": {"type": "string", "description": "Why it lost."}
                        }, "required": ["option"]}},
                    "supersedes": {"type": "integer", "description": "Id of the earlier decision this replaces."}
                }, "required": ["decision"]})
            },
        },
        ToolDef {
            name: "project_start_slice",
            description: "Start a slice session (its own git worktree) on an existing task. \
                For new work call `tasks_create` first. Returns at once with `started`, \
                `queued` (the maximum number of slices is running; it starts when one is \
                archived), `denied`, or `pending` (the user is asked to approve; the answer \
                arrives later as a message, \"project_start_slice <name> approved\" or \"... \
                denied\"). Do not message the slice until Dovetail sends you \"slice <name> \
                ready\"; a setup failure arrives the same way. The brief becomes the slice's \
                first prompt, so make it complete: goal, scope, files, checks to run. The \
                slice works in one of the project's repos: name it with `repo` when the \
                project has several (refused without it); with one it may be left out. Pick \
                `driver` (`claude` by default, or `agy`; an agy slice cannot receive \
                SendMessage), the session's `model` (optional, default `sonnet` on `claude`, \
                or an agy family such as `claude-opus-5-5` or `gemini-3.8-flash` on `agy`), and \
                `effort` for the work. An unknown model is `denied`; if the model or effort did not take, \
                you are told in a message. `title` is the gist the user reads first in Needs you \
                when the start waits for approval, about 60 characters.",
            schema: || {
                json!({"type": "object", "properties": {
                    "title": title_property(),
                    "task": {"type": "integer", "description": "Id of an existing task."},
                    "name": {"type": "string", "description": "Short slice name, used for the branch and worktree."},
                    "brief": {"type": "string", "description": "The slice's first prompt."},
                    "repo": {"type": "string", "description": "The repo it works in, by name, as Dovetail listed it to you. Required when the project has several repos."},
                    "driver": {"type": "string", "enum": ["claude", "agy"], "description": "Optional, default claude. Set to `agy` to run the slice on agy (note: an agy slice cannot receive SendMessage)."},
                    "model": {"type": "string", "description": "Optional (default sonnet on claude, or agy's default on agy). The model the slice runs on: a Claude alias/id, or an agy family (`claude-opus-5-5`, `gemini-3.8-flash`)."},
                    "effort": {"type": "string", "enum": ["low", "medium", "high", "xhigh", "max"], "description": "The slice's effort level. Left out, the driver's default applies."}
                }, "required": ["title", "task", "name", "brief"]})
            },
        },
        ToolDef {
            name: "project_add",
            description: "Make the folder you run in a Dovetail project, so its tasks, inbox \
                and this conversation are kept. Call it only when the user asks for that. Until \
                then everything lives in memory and is lost when Dovetail quits. Takes no \
                arguments; calling it on a folder that is already a project does nothing.",
            schema: || json!({"type": "object", "properties": {}}),
        },
        ToolDef {
            name: "project_archive_slice",
            description: "Archive a slice once its work is done, normally right after its PR \
                is merged and you have pulled. It stops the slice's session and removes its \
                worktree and `dovetail/*` branch, freeing a place for a queued slice. Returns \
                `archived` when it is gone, or `waiting_for_user` when the worktree has \
                uncommitted or unpushed work: the user is asked before anything is lost, and \
                their answer arrives later as a message (\"slice <name> archived\" or \"... \
                kept\"). Fails for an unknown or already archived name.",
            schema: || {
                json!({"type": "object", "properties": {
                    "name": {"type": "string", "description": "The slice's name, as given to `project_start_slice`."}
                }, "required": ["name"]})
            },
        },
        ToolDef {
            name: "tasks_archive",
            description: "Archive a finished task. Its live slices are archived first, with \
                `project_archive_slice`'s rules (unsaved work waits for the user), and its queued \
                slice starts are dropped. Returns `archived`, or `waiting_for_user` if a slice \
                still waits for the user.",
            schema: || {
                json!({"type": "object", "properties": {
                    "id": {"type": "integer", "description": "The task's id."}
                }, "required": ["id"]})
            },
        },
        ToolDef {
            name: "tasks_list",
            description: "Find tasks: one line each with id, status, bucket, priority, effort, \
                criterion id (if set), title and live slice, ordered Now, Next, Unsorted, Later, \
                then by priority. Archived tasks are left out unless asked for. Use `tasks_get` \
                for one task's notes, criterion text and decisions.",
            schema: || {
                json!({"type": "object", "properties": {
                    "bucket": {"type": "string", "enum": ["now", "next", "unsorted", "later"], "description": "Only tasks in this bucket."},
                    "status": {"type": "string", "enum": ["todo", "in_progress", "done", "archived"], "description": "Only tasks with this status."},
                    "include_archived": {"type": "boolean", "default": false, "description": "Also list archived tasks."}
                }})
            },
        },
        ToolDef {
            name: "tasks_get",
            description: "Read one task in full: status, bucket, priority, effort, criterion \
                (id and text), notes, follow-up and related ids, its live slices, and its \
                decision log oldest first (text, why, rejected alternatives, what superseded \
                what, user or agent). Use it to brief a slice or hand a reviewer the decisions \
                as spec.",
            schema: || {
                json!({"type": "object", "properties": {
                    "id": {"type": "integer", "description": "The task's id."}
                }, "required": ["id"]})
            },
        },
        ToolDef {
            name: "tasks_update",
            description: "Change a task's bucket, priority, title, notes, effort or criterion; \
                only the fields you give change. Use it to re-sort, re-prioritise, or move a \
                task to another effort or criterion. Status is not yours to set: Dovetail moves \
                a task to in progress, review and done from what its slice and pull request do. \
                Moving a task into Now is allowed; the user sees it flagged as new until they \
                look at it. Moving to a different effort without `criterion` clears the previous \
                criterion; pass `criterion: null` to clear it explicitly. To archive a task use \
                `tasks_archive`. Returns the task's new `tasks_list` line. Fails for an unknown \
                or archived task.",
            schema: || {
                json!({"type": "object", "properties": {
                    "id": {"type": "integer", "description": "The task's id."},
                    "bucket": {"type": "string", "enum": ["now", "next", "later", "unsorted"], "description": "New bucket; `unsorted` clears it."},
                    "p_level": {"type": ["string", "null"], "enum": ["P0", "P1", "P2", "P3", null], "description": "New priority, P0 highest; null clears it."},
                    "title": {"type": "string", "description": "New short imperative title."},
                    "notes": {"type": "string", "description": "New notes; they replace the old ones, so include what should stay."},
                    "effort": {"type": "integer", "description": "Move the task to this open effort's id."},
                    "criterion": {"type": ["integer", "null"], "description": "Acceptance criterion id belonging to the task's effort; null clears it."}
                }, "required": ["id"]})
            },
        },
        ToolDef {
            name: "tasks_propose_done",
            description: "Ask the user to mark a task done (not while its slice is still in \
                progress). The user answers y/n in Needs you and you get a message; give \
                evidence they can check. `title` is the gist the user reads first in Needs you, \
                about 60 characters.",
            schema: || {
                json!({"type": "object", "properties": {
                    "title": title_property(),
                    "task": {"type": "integer", "description": "The task's id."},
                    "evidence": {"type": "string", "description": "What shows it is done: merged PR, passing test, finding."}
                }, "required": ["title", "task", "evidence"]})
            },
        },
        ToolDef {
            name: "efforts_list",
            description: "List the project's efforts with their id, name, kind, status, goal or \
                question, \"where was I\" card (if set), acceptance criteria (`[id] [state] text` \
                and evidence), and non-archived tasks. Closed efforts are omitted unless \
                `include_closed` is true.",
            schema: || {
                json!({"type": "object", "properties": {
                    "include_closed": {"type": "boolean", "default": false, "description": "Also include closed efforts."}
                }})
            },
        },
        ToolDef {
            name: "efforts_create",
            description: "Create a new effort in the project. The name is converted to lower \
                kebab case and must be unique. Returns the new effort's id and name.",
            schema: || {
                json!({"type": "object", "properties": {
                    "name": {"type": "string", "description": "Effort name (converted to lower kebab case)."},
                    "kind": {"type": "string", "enum": ["feature", "fix", "cleanup", "research", "experiment"], "description": "What sort of work this effort is."},
                    "question_or_goal": {"type": "string", "description": "The question it answers or the goal it reaches, in one line."}
                }, "required": ["name", "kind", "question_or_goal"]})
            },
        },
        ToolDef {
            name: "efforts_update",
            description: "Update an effort's name, kind, or question/goal; only the fields you \
                give change. Closing or reopening an effort stays user-only: use \
                `efforts_propose_close`. Unsorted cannot be renamed.",
            schema: || {
                json!({"type": "object", "properties": {
                    "id": {"type": "integer", "description": "The effort's id."},
                    "name": {"type": "string", "description": "New name (converted to lower kebab case)."},
                    "kind": {"type": "string", "enum": ["feature", "fix", "cleanup", "research", "experiment"], "description": "New effort kind."},
                    "question_or_goal": {"type": "string", "description": "New question or goal."}
                }, "required": ["id"]})
            },
        },
        ToolDef {
            name: "efforts_add_criterion",
            description: "Add an open acceptance criterion to an effort. Returns the new \
                criterion's id and confirms the effort.",
            schema: || {
                json!({"type": "object", "properties": {
                    "effort": {"type": "integer", "description": "The effort's id."},
                    "text": {"type": "string", "description": "What must be true for this criterion to be met."}
                }, "required": ["effort", "text"]})
            },
        },
        ToolDef {
            name: "efforts_update_criterion",
            description: "Reword an acceptance criterion while keeping its state (`open`, \
                `claimed`, or `met`) and any recorded evidence.",
            schema: || {
                json!({"type": "object", "properties": {
                    "id": {"type": "integer", "description": "The criterion's id."},
                    "text": {"type": "string", "description": "The updated wording."}
                }, "required": ["id", "text"]})
            },
        },
        ToolDef {
            name: "efforts_remove_criterion",
            description: "Remove an `open` or `claimed` acceptance criterion, clearing \
                `criterion_id` on any tasks serving it. Refused for a `met` criterion: the user \
                must return it to open first.",
            schema: || {
                json!({"type": "object", "properties": {
                    "id": {"type": "integer", "description": "The criterion's id."}
                }, "required": ["id"]})
            },
        },
        ToolDef {
            name: "efforts_set_where_was_i",
            description: "Update an effort's \"where was I\" card so the user sees where things \
                stand on return. Partial update: omitted fields keep their current value; an \
                empty string clears that field.",
            schema: || {
                json!({"type": "object", "properties": {
                    "effort": {"type": "integer", "description": "The effort's id."},
                    "last_done": {"type": "string", "description": "The last thing that got done. Omit to keep; \"\" clears."},
                    "waits_on_you": {"type": "string", "description": "What is waiting on the user. Omit to keep; \"\" clears."},
                    "next_step": {"type": "string", "description": "What comes next. Omit to keep; \"\" clears."}
                }, "required": ["effort"]})
            },
        },
        ToolDef {
            name: "efforts_propose_close",
            description: "Ask the user to close an effort, or with `reopen` to reopen a closed \
                one. The user answers y/n in Needs you and you get a message; say why. `title` \
                is the gist the user reads first in Needs you, about 60 characters.",
            schema: || {
                json!({"type": "object", "properties": {
                    "title": title_property(),
                    "effort": {"type": "integer", "description": "The effort's id."},
                    "why": {"type": "string", "description": "Why it should be closed (or reopened): what is met or what changed."},
                    "reopen": {"type": "boolean", "default": false, "description": "Propose reopening a closed effort instead."}
                }, "required": ["title", "effort", "why"]})
            },
        },
        ToolDef {
            name: "efforts_propose_plan",
            description: "Show the user the plan of an effort's next build, for their go. An \
                effort has one build at a time: one job, done by one area, with a fresh review; \
                then the user tries it. With several `jobs` it is large, and Dovetail has the \
                whole reviewed once more at the end; split work only when each part is really \
                big. A job waits for the jobs in its `after`. Nothing starts \
                before the go: `areas_start_job` is refused. Call it again to change a plan that \
                has no go yet. The answer arrives as a message.",
            schema: || {
                json!({"type": "object", "properties": {
                    "effort": {"type": "integer", "description": "The effort's id. Not Unsorted."},
                    "jobs": {"type": "array", "minItems": 1, "maxItems": MAX_PLANNED_JOBS, "description": "Its jobs, one for each task. Usually one.", "items": {
                        "type": "object", "properties": {
                            "task": {"type": "integer", "description": "The task it does: an existing one of this effort."},
                            "area": {"type": "string", "description": "The area that does it, by name."},
                            "after": {"type": "array", "items": {"type": "integer"}, "description": "The tasks of this plan whose jobs must be finished first, when it builds on their work."}
                        }, "required": ["task", "area"]
                    }},
                    "repo": {"type": "string", "description": "The repo, by name; all jobs of a build work in one. Left out: the repo of the areas' paths, or the only one."},
                    "size": {"type": "string", "description": "For one job: `medium`, `small`, or a size of the user's own; `areas_list` shows each with its stages. Several jobs are always `large`. Left out: as in the plan before, or medium."},
                    "plan": {"type": "string", "maxLength": PLAN_MAX, "description": "At most one page of Markdown, in the user's words: the goal, done when, how it is built, risks, what you took as recommended."}
                }, "required": ["effort", "jobs", "plan"]})
            },
        },
        ToolDef {
            name: "coordination_report",
            description: "Report to the coordinator about your task. Use it instead of \
                SendMessage for reports: when something worth knowing happened (`progress`), \
                when your work is ready for review, normally with its pull request open \
                (`done`), and when you cannot go on without the coordinator (`blocked`). The \
                coordinator gets the report as a message and the user sees it as one line. \
                `done` moves your task to review.",
            schema: || {
                json!({"type": "object", "properties": {
                    "state": {"type": "string", "enum": ["progress", "done", "blocked"], "description": "Where the work stands."},
                    "summary": {"type": "string", "description": "What happened, in a line or two: what changed, what you ran, what you need."},
                    "pr": {"type": "integer", "description": "The pull request number, if the report is about one."}
                }, "required": ["state", "summary"]})
            },
        },
        ToolDef {
            name: "coordination_claim_criterion",
            description: "Say an acceptance criterion of an effort is met, with the evidence: \
                a pull request, a test that passes, a finding. The criterion becomes claimed \
                and waits in Needs you; only the user can approve it as met, or send it \
                back. Claim only what you can show. `title` is the gist the user reads first in \
                Needs you, about 60 characters. Fails for an unknown criterion, one already \
                met, or empty evidence.",
            schema: || {
                json!({"type": "object", "properties": {
                    "criterion": {"type": "integer", "description": "The criterion's id."},
                    "evidence": {"type": "string", "description": "What shows it is met, specific enough for the user to check: PR number, test name, finding id."},
                    "title": title_property()
                }, "required": ["criterion", "evidence", "title"]})
            },
        },
        ToolDef {
            name: "coordination_finish_stage",
            description: "End your stage of the job, for an area and the reviewer of its work. \
                `pass`: the stage is done, and Dovetail starts the next one. `back` (reviewer \
                only): something must be fixed; `page` lists it. `blocked`: you cannot go on \
                without an answer. An area commits its work first; at the end of the job it also \
                gives `notes`. Then end your turn, unless the answer gives you the next stage.",
            schema: || {
                json!({"type": "object", "properties": {
                    "result": {"type": "string", "enum": ["pass", "back", "blocked"], "description": "How the stage ended."},
                    "why": {"type": "string", "description": "One line: what is done, or what is missing."},
                    "page": {"type": "string", "description": "What the stage leaves: what you built and ran, what you found, or where it landed."},
                    "notes": {"type": "string", "maxLength": NOTES_MAX, "description": "An area's whole notes, rewritten, at the end of a job: what the area looks after, what is unfinished, traps, and decisions that bind it."},
                    "to_try": {"type": "string", "description": "An area's build stage, when its message asks for it: in a line or two, what the user opens, what they do there and what to look for. If they have to install or update something first, begin with that."}
                }, "required": ["result", "why"]})
            },
        },
        ToolDef {
            name: "areas_list",
            description: "Every area of the project, on or off: its paths, notes and last job; \
                and the sizes work can have, each with its stages. Read it before you plan or \
                give work out, and reuse an area that fits.",
            schema: || json!({"type": "object", "properties": {}}),
        },
        ToolDef {
            name: "areas_create",
            description: "Make an area: a part of the project that keeps one worker, whose notes \
                last from job to job. Start with few and large ones. A project has at most six; \
                the next is refused with the list, so close or merge one first. Tell the user.",
            schema: || {
                json!({"type": "object", "properties": {
                    "name": {"type": "string", "description": "One or two plain words, such as \"Core\"."},
                    "paths": paths_property(),
                    "notes": {"type": "string", "maxLength": NOTES_MAX, "description": "What it should know from the start."}
                }, "required": ["name", "paths"]})
            },
        },
        ToolDef {
            name: "areas_update",
            description: "Change an area's name, paths or notes. What you give replaces what was \
                there. Refused for a new name while it has a job.",
            schema: || {
                json!({"type": "object", "properties": {
                    "area": {"type": "string", "description": "The area, by name."},
                    "name": {"type": "string", "description": "Its new name."},
                    "paths": paths_property(),
                    "notes": {"type": "string", "maxLength": NOTES_MAX, "description": "Its whole notes now."}
                }, "required": ["area"]})
            },
        },
        ToolDef {
            name: "areas_close",
            description: "Close an area for good. With `into`, another area gets its paths and \
                notes: that merges the two. Refused while it has a job.",
            schema: || {
                json!({"type": "object", "properties": {
                    "area": {"type": "string", "description": "The area, by name."},
                    "into": {"type": "string", "description": "The area that gets its paths and notes."}
                }, "required": ["area"]})
            },
        },
        ToolDef {
            name: "areas_start_job",
            description: "Give an area a job on an existing task. Dovetail runs it: the area \
                builds, a fresh reviewer checks, the area lands it and writes its notes. You get \
                a message when it is finished or stops. It waits for its turn (`queued`) while its \
                area works, a job it depends on is not finished, or as much runs as this machine \
                allows; small work goes first, then builds in the user's order. Give all jobs of \
                a build at once. Answers `pending` when the user must approve first. The brief is \
                all the area and the reviewer get, so make it complete: goal, what done means, \
                scope, files.",
            schema: || {
                json!({"type": "object", "properties": {
                    "title": title_property(),
                    "area": {"type": "string", "description": "The area, by name."},
                    "task": {"type": "integer", "description": "Id of an existing task."},
                    "brief": {"type": "string", "description": "What to do and what done means."},
                    "size": {"type": "string", "description": "Only for work without a plan: `small`, for a clear job with no open choices, or a size of the user's own that has no `shape` among its stages (`areas_list` shows them). Everything else needs the user's go on a plan first (`efforts_propose_plan`), and its size is the plan's."},
                    "repo": {"type": "string", "description": "The repo, by name. Left out: the repo of the area's paths, or the only one."},
                    "model": {"type": "string", "description": "`haiku`, `sonnet` (default), `opus` or a full model id."},
                    "effort": {"type": "string", "enum": ["low", "medium", "high", "xhigh", "max"], "description": "Left out: Claude Code's default."}
                }, "required": ["title", "area", "task", "brief"]})
            },
        },
        ToolDef {
            name: "areas_decide_job",
            description: "Answer a job that stopped: blocked, sent back twice, or cut off by a \
                restart. `continue` sends `message` and the job goes on where it stopped. `drop` \
                gives it up; its branch stays.",
            schema: || {
                json!({"type": "object", "properties": {
                    "job": {"type": "integer", "description": "The job's number."},
                    "decision": {"type": "string", "enum": ["continue", "drop"], "description": "Go on, or give up."},
                    "message": {"type": "string", "description": "The answer, for `continue`."}
                }, "required": ["job", "decision"]})
            },
        },
        ToolDef {
            name: "canvas_add_block",
            description: "Add a block to an effort's canvas, to lay out what you found in a \
                shape that shows the gaps. `question_tree`: a root question with sub-questions \
                and the findings that answer them. `options_compare`: options side by side, \
                each with its evidence below it. `free_area`: no structure. Dovetail puts the \
                block in empty space; nothing on the canvas moves. Pick the layout that fits \
                the question. Pass `effort` explicitly when working across efforts; otherwise it \
                defaults to the session's effort or the effort the user last tagged. Returns the \
                block's id and confirms the effort (id and name), for `canvas_add_card`.",
            schema: || {
                json!({"type": "object", "properties": {
                    "layout": {"type": "string", "enum": ["question_tree", "options_compare", "free_area"], "description": "How the block lays out its cards."},
                    "title": {"type": "string", "description": "What the block is about: the root question, the choice being compared."},
                    "effort": {"type": "integer", "description": "The effort's id; pass explicitly when working across efforts (defaults to the session's or last tagged effort)."}
                }, "required": ["layout", "title"]})
            },
        },
        ToolDef {
            name: "canvas_add_card",
            description: "Add a card to an effort's canvas, so the user sees what you found or \
                thought. With `block`, Dovetail puts it in that block where there is room: \
                with `under`, below that card and linked from it (a question tree: the \
                question it answers; an options compare: the option it is evidence for). \
                Without `block` it goes to the incoming strip and the user places it. Use \
                `canvas_move_card` or `canvas_remove_card` to move or remove a card later. An \
                `idea` or `question` carries its own `text`. A `finding`, `source`, `decision` \
                or `task` card points at something that already exists: give its id as \
                `reference` (a finding's or source's number, a decision's number, a task's \
                number); the card shows its title and nothing is copied. Fails for a reference \
                that does not exist. Pass `effort` explicitly when working across efforts; \
                otherwise it defaults to the block's effort, else the session's or last tagged \
                effort. Returns the card's id and confirms the effort (id and name).",
            schema: || {
                json!({"type": "object", "properties": {
                    "kind": {"type": "string", "enum": ["idea", "question", "finding", "source", "decision", "task"], "description": "What the card is."},
                    "text": {"type": "string", "description": "The words of an idea or question card; leave out for the other kinds."},
                    "reference": {"type": "string", "description": "The id of the finding, source, decision or task the card points at; leave out for an idea or question."},
                    "block": {"type": "integer", "description": "The block to put it in (from `canvas_add_block`); leave out for the incoming strip."},
                    "under": {"type": "integer", "description": "A card in that block to put it under and link it from."},
                    "effort": {"type": "integer", "description": "The effort's id; pass explicitly when working across efforts (defaults to the block's, else the session's or last tagged effort)."}
                }, "required": ["kind"]})
            },
        },
        ToolDef {
            name: "canvas_link_cards",
            description: "Link two cards of one effort, such as a question to the finding that \
                answers it. Linking them again changes the label. Cards are named by the ids \
                `canvas_add_card` returned.",
            schema: || {
                json!({"type": "object", "properties": {
                    "from": {"type": "integer", "description": "The card the link starts at (the question, the parent)."},
                    "to": {"type": "integer", "description": "The card it leads to."},
                    "label": {"type": "string", "description": "What the link says, if anything."}
                }, "required": ["from", "to"]})
            },
        },
        ToolDef {
            name: "canvas_remove_card",
            description: "Remove a card from an effort's canvas or incoming strip, along with \
                any links attached to it.",
            schema: || {
                json!({"type": "object", "properties": {
                    "id": {"type": "integer", "description": "The card's id."}
                }, "required": ["id"]})
            },
        },
        ToolDef {
            name: "canvas_move_card",
            description: "Move a card to an effort's incoming strip (omit `block`) or into a \
                specific `block` belonging to that effort. Any links connecting cards across \
                different efforts are dropped.",
            schema: || {
                json!({"type": "object", "properties": {
                    "id": {"type": "integer", "description": "The card's id."},
                    "effort": {"type": "integer", "description": "The target effort's id."},
                    "block": {"type": "integer", "description": "Optional block id in `effort`; omit to place in `effort`'s incoming strip."}
                }, "required": ["id", "effort"]})
            },
        },
        ToolDef {
            name: "design_declare_variants",
            description: "Declare what the user can switch in your running web preview, so \
                Dovetail's variant panel lists it. Send the whole list each time; it replaces \
                the last one. A slot is one thing to switch, with a `level`: `global` (the \
                whole page: a theme, a layout), `component` (one part: the header, the footer) \
                or `content` (one piece of content: a line of text), and its `options` (1 to 8 \
                strings). Name slots so they work as a JavaScript property: `theme`, \
                `header`, `hero_text`. Dovetail sends the user's picks to your page with \
                `postMessage` on load and on every change, to the page's window: \
                `{ dovetailVariants: { <slot name>: <option>, ... } }`, every declared slot \
                each time. You write the page code that applies it, for example \
                `addEventListener('message', e => { const v = e.data?.dovetailVariants; if (v) \
                for (const [k, o] of Object.entries(v)) document.documentElement.dataset[k] = \
                o; })`, and the CSS or components that react. Nothing else is added to your \
                page. The user mixes options freely, then presses \"Keep this combination\": \
                you then get a message naming the chosen options. Make them permanent, delete \
                the other options and the switching code, and call this tool again with what \
                is left (`slots: []` when nothing is). Slice only. Every problem with the list \
                comes back at once.",
            schema: || {
                json!({"type": "object", "properties": {
                    "slots": {"type": "array", "maxItems": 12, "description": "Every slot, in the order the panel shows them. Empty clears the list.", "items": {
                        "type": "object", "properties": {
                            "name": {"type": "string", "description": "The slot's key; unique; the page reads it."},
                            "level": {"type": "string", "enum": ["global", "component", "content"]},
                            "options": {"type": "array", "items": {"type": "string"}, "minItems": 1, "maxItems": 8, "description": "The choices; the page receives one of these strings."},
                            "kept": {"type": "string", "description": "The option already made permanent, if any; must be one of `options`."}
                        }, "required": ["name", "level", "options"]
                    }}
                }, "required": ["slots"]})
            },
        },
        ToolDef {
            name: "research_start_round",
            description: "Open the next round of a research task: a fan-out of subagents under \
                the user's criteria. Call it before you launch research subagents; while it is \
                open, Dovetail files each subagent's full report and the sources it actually \
                fetched or read, outside your context. Put the user's criteria in `brief`, \
                verbatim where you can. Set `kind` to `decision` when the user wants a recommendation \
                to choose by, `question` for a plain question. One round is open at a time: a \
                round requested while another is open is queued, and you are told when it \
                opens. `research_write_report` closes the open one. Returns \
                `{round, dir, status}` with status `open`, or `{round, status: \"queued\", \
                position}`: then wait for the message \"Round N for #T is now open\" before \
                you launch its subagents. Errors: unknown or archived task, an empty brief.",
            schema: || {
                json!({"type": "object", "properties": {
                    "task": {"type": "integer", "description": "Id of an existing task (the question)."},
                    "brief": {"type": "string", "description": "The user's criteria for this round, verbatim where possible."},
                    "kind": {"type": "string", "enum": ["decision", "question"], "description": "Whether the task makes a decision (report follows the decision template) or asks a question. Optional."}
                }, "required": ["task", "brief"]})
            },
        },
        ToolDef {
            name: "research_write_report",
            description: "Store the report of a research task and close its open round. Send the \
                whole report each time; it replaces the last one. Cite findings as [F3] and \
                sources as [S12], using the ids Dovetail shows; a citation that does not exist \
                refuses the write and the error lists the ids that do. Dovetail also flags \
                factual claims without a citation and key figures without a label (Sourced, \
                Derived or Estimate) in the result, and writes the \"Evidence: N sources, M \
                independent\" line itself. A task marked as a decision needs the template \
                sections (Key figures, Options, What would change this, Open questions). \
                Returns `{written, uncited, unlabelled_figures, citations_resolved}`.",
            schema: || {
                json!({"type": "object", "properties": {
                    "task": {"type": "integer", "description": "Id of the research task."},
                    "body": {"type": "string", "description": "The whole report in markdown, citing findings as [F3] and sources as [S12]. Rewrites the previous report."}
                }, "required": ["task", "body"]})
            },
        },
        ToolDef {
            name: "research_propose",
            description: "Propose an idea or a decision from research to the user. It never \
                writes anything itself: the proposal goes to the user's inbox, and the call \
                returns `pending` at once. If the user accepts, an idea becomes a follow-up \
                task in Unsorted (or a new round), and a decision is logged with its evidence; \
                either way the answer arrives later as a message. A `decision` needs \
                `evidence`: the finding and source ids it rests on, like [\"F3\", \"S12\"]. Use \
                this instead of settling a research question in prose or with `core_log_decision`. \
                `title` is the gist the user reads first in Needs you, about 60 characters.",
            schema: || {
                json!({"type": "object", "properties": {
                    "title": title_property(),
                    "task": {"type": "integer", "description": "Id of the research task."},
                    "kind": {"type": "string", "enum": ["idea", "decision"]},
                    "text": {"type": "string", "description": "The idea, or the decision in one line."},
                    "evidence": {"type": "array", "items": {"type": "string"}, "description": "Finding and source ids, e.g. [\"F3\", \"S12\"]. Required for a decision."},
                    "why": {"type": "string"},
                    "alternatives": {"type": "array", "items": {
                        "type": "object", "properties": {
                            "option": {"type": "string"},
                            "why_not": {"type": "string"}
                        }, "required": ["option"]}}
                }, "required": ["title", "task", "kind", "text"]})
            },
        },
        ToolDef {
            name: "research_get",
            description: "Read one stored research document, so you can cite it without keeping \
                it in context: the latest `report`, a round's brief (`round:N`), a `finding:N` \
                or a `source:N` (the numbers in [F3] and [S12]). Long documents are cut, with \
                the file's path at the end.",
            schema: || {
                json!({"type": "object", "properties": {
                    "task": {"type": "integer", "description": "Id of the research task."},
                    "what": {"type": "string", "description": "`report`, `round:N`, `finding:N` or `source:N`."}
                }, "required": ["task", "what"]})
            },
        },
        ToolDef {
            name: "home_list_projects",
            description: "List every registered project (excluding Tangents) with its id, name, \
                kind (`code` or `research`), repo/working paths, last opened time, open task \
                count, and Needs you count.",
            schema: || json!({"type": "object", "properties": {}}),
        },
        ToolDef {
            name: "home_project_summary",
            description: "Read a registered project's `state.db` read-only and return its open \
                efforts, Now/Next tasks, and unresolved Needs you items (inbox items and claimed \
                criteria).",
            schema: || {
                json!({"type": "object", "properties": {
                    "project": {"type": "string", "description": "Registered project id (or display name)."}
                }, "required": ["project"]})
            },
        },
        ToolDef {
            name: "home_open_project",
            description: "Open a registered project by id. When `prompt` is omitted, Dovetail \
                switches to that project immediately. When `prompt` is provided, Dovetail asks \
                the user to confirm (y/n) before switching and forwarding the prompt to the \
                project's coordinator.",
            schema: || {
                json!({"type": "object", "properties": {
                    "id": {"type": "string", "description": "Registered project id."},
                    "prompt": {"type": "string", "description": "Optional initial prompt to forward to the project's coordinator after user confirmation."}
                }, "required": ["id"]})
            },
        },
        ToolDef {
            name: "home_create_project",
            description: "Propose adding a folder as a Dovetail project, or a new research \
                project. Always asks the user to confirm (y/n); once added, the user is asked \
                whether to open it.",
            schema: || {
                json!({"type": "object", "properties": {
                    "name": {"type": "string", "description": "Display name for the new project."},
                    "kind": {"type": "string", "enum": ["code", "research"], "description": "Whether this is a code or research project."},
                    "path": {"type": "string", "description": "The folder: a git repository for `code`, optional for `research`."}
                }, "required": ["name", "kind"]})
            },
        },
        ToolDef {
            name: "config_propose",
            description: "Propose changes to Dovetail's config.toml, or to the pipeline file with \
                the sizes and stages of work; the user approves the exact \
                diff y/n in Needs you, and you get a message saying what applied live and what \
                needs a restart. Never edit these files yourself. `title` is the gist the user reads first in Needs you, about 60 \
                characters.",
            schema: || {
                json!({"type": "object", "properties": {
                    "file": {"type": "string", "enum": ["config", "pipeline", "project_pipeline"], "description": "`config` (default) is config.toml. `pipeline` is the sizes and stages of work in every project, `project_pipeline` replaces parts of it for this one."},
                    "changes": {"type": "array", "items": {"type": "object", "properties": {
                        "key": {"type": "string", "description": "Dotted key: max_slices, memory.slice_gb, suites.slice, mcp.<name>. In a pipeline file: pipeline.<size> with the list of its stages, such as [\"shape\", \"build\", \"security\", \"review\", \"land\", \"try\"], and stage.<name> with {\"who\": \"worker\" or \"reviewer\", \"prompt\": \"<name>.md\"} for a stage of the user's own."},
                        "value": {"description": "New value (an object becomes a table); null removes the key."}
                    }, "required": ["key", "value"]}},
                    "prompts": {"type": "array", "description": "For a pipeline file: the prompt files to write with it, new or changed, each whole. How a stage ends is added by Dovetail.", "items": {"type": "object", "properties": {
                        "name": {"type": "string", "description": "Such as security.md."},
                        "text": {"type": "string", "description": "What to do in this stage, in Markdown."}
                    }, "required": ["name", "text"]}},
                    "why": {"type": "string", "description": "Why, in a line, for the user."},
                    "title": title_property()
                }, "required": ["title", "why"]})
            },
        },
    ]
}

#[cfg(test)]
mod tests {
    use dovetail_tools::{Role, TOOLS};

    use super::*;

    #[test]
    fn every_tool_has_one_definition_with_an_object_schema() {
        let defs = tool_defs();
        let mut names: Vec<&str> = defs.iter().map(|d| d.name).collect();
        let mut shared: Vec<&str> = TOOLS.iter().map(|t| t.name).collect();
        names.sort_unstable();
        shared.sort_unstable();
        assert_eq!(
            names, shared,
            "tool_defs() must follow dovetail_tools::TOOLS"
        );
        for def in defs {
            assert_eq!((def.schema)()["type"], "object", "{}", def.name);
        }
    }

    /// Every tool that puts something in Needs you asks for its short title (task #69).
    #[test]
    fn every_raising_tool_requires_a_title() {
        // `core_ask_user` is not among them: a round has a title on each question, and a schema
        // cannot require one only for a single question.
        let raising = [
            "project_start_slice",
            "areas_start_job",
            "tasks_propose_done",
            "efforts_propose_close",
            "research_propose",
            "config_propose",
            "coordination_claim_criterion",
        ];
        let defs = tool_defs();
        for name in raising {
            let def = defs
                .iter()
                .find(|d| d.name == name)
                .unwrap_or_else(|| panic!("no tool {name}"));
            let schema = (def.schema)();
            assert_eq!(schema["properties"]["title"], title_property(), "{name}");
            let required = schema["required"].as_array().expect("required");
            assert!(
                required.iter().any(|r| r == "title"),
                "{name}: {required:?}"
            );
        }
    }

    #[test]
    fn tools_list_shows_the_suites_tools_then_their_old_names() {
        let names = |suites: &[Suite]| -> Vec<String> {
            tools_list(suites)
                .iter()
                .map(|t| t["name"].as_str().unwrap_or_default().to_owned())
                .collect()
        };
        assert_eq!(
            names(Role::SideChat.default_suites()),
            [
                "core_ask_user",
                "core_add_option",
                "core_withdraw_question",
                "core_report_status",
                "core_log_decision",
                "ask_user",
                "report_status",
                "log_decision"
            ]
        );
        let slice = names(Role::Slice.default_suites());
        assert!(
            slice.contains(&"core_log_decision".to_owned())
                && slice.contains(&"design_declare_variants".to_owned())
        );
        assert!(!slice.iter().any(|n| n.contains("slice")
            || n.starts_with("tasks_")
            || n.starts_with("efforts_")
            || n.starts_with("config_")));
        let coordinator = names(Role::Coordinator.default_suites());
        assert_eq!(coordinator.len(), TOOLS.len() - 4 + 11, "{coordinator:?}");
        assert!(!coordinator.iter().any(|n| n.starts_with("home_")));
        assert!(coordinator.contains(&"config_propose".to_owned()));
        assert!(names(Role::EffortLead.default_suites()).contains(&"config_propose".to_owned()));
        let home = names(Role::Home.default_suites());
        assert_eq!(
            home,
            [
                "core_ask_user",
                "core_add_option",
                "core_withdraw_question",
                "core_report_status",
                "core_log_decision",
                "home_list_projects",
                "home_project_summary",
                "home_open_project",
                "home_create_project",
                "config_propose",
                "ask_user",
                "report_status",
                "log_decision",
            ]
        );
        let alias = tools_list(&[Suite::Project])
            .into_iter()
            .find(|t| t["name"] == "start_slice")
            .expect("the old name is listed");
        assert!(
            alias["description"]
                .as_str()
                .is_some_and(|d| d.contains("`project_start_slice`"))
        );
    }
}
