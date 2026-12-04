//! Tahap perencanaan: PM, Arsitek, Desainer, kritik, dan persetujuan.

use std::io::{BufRead, IsTerminal, Write};
use std::path::PathBuf;
use std::sync::Arc;

use serde_json::{Map, Value, json};

use super::finish::pm_journal;
use super::{CONTRACT_RULES, CallOpts, Run, Validate, norm, s_of, stop, strs};
use crate::error::Status;
use crate::{contract, events, say, skills};

pub fn planning_vars(run: &Run, revision: &str) -> Map<String, Value> {
    let mut m = Map::new();
    m.insert("feature".into(), run.get("feature"));
    m.insert("repo".into(), json!(run.repo.display().to_string()));
    m.insert("repos".into(), json!(run.repo_list()));
    m.insert("context".into(), json!(run.path("context.md").display().to_string()));
    m.insert("revision".into(), json!(revision));
    m
}

pub(super) fn planning_file(run: &Run, name: &str, rnd: &str) -> PathBuf {
    if rnd == "0" {
        run.path(&format!("{name}.json"))
    } else {
        run.path(&format!("{name}-r{rnd}.json"))
    }
}

fn p(path: &std::path::Path) -> Value {
    json!(path.display().to_string())
}

struct Part<'a> {
    kind: &'a str,
    name: &'a str,
    rnd: &'a str,
    revision: &'a str,
    enabled: bool,
    schema_name: Option<&'a str>,
    validate: Option<Validate>,
    extra: Map<String, Value>,
}

async fn planning_part(run: &Arc<Run>, part: Part<'_>) -> anyhow::Result<Option<Value>> {
    let roles = run.roles_of(part.kind);
    let path = planning_file(run, part.name, part.rnd);
    if let (true, Some(role), false) = (part.enabled, roles.first(), path.exists()) {
        let pm = s_of(&run.s(), "team_pm");
        if !pm.is_empty() && matches!(part.kind, "architect" | "designer") {
            let file = planning_file(run, "product", part.rnd);
            run.ev("team_message", json!({"frm": pm, "to": role, "action": "brief", "file": file.file_name().map(|f| f.to_string_lossy().into_owned())}))?;
        }
        let mut vars = planning_vars(run, part.revision);
        vars.extend(part.extra);
        let opts = CallOpts {
            schema_name: part.schema_name.map(str::to_string),
            validate: part.validate,
            ..CallOpts::default()
        };
        let (data, agent) = run.call(role, part.rnd, vars, opts).await?;
        events::write_json(&path, &data)?;
        let file = path.file_name().map(|f| f.to_string_lossy().into_owned());
        run.ev(
            "handoff",
            json!({"frm": format!("{role} ({agent})"), "to": "orchestrator", "file": file, "note": data["summary"]}),
        )?;
    }
    Ok(events::read_json(&path))
}

async fn plan_product(run: &Arc<Run>, rnd: &str, revision: &str) -> anyhow::Result<Option<Value>> {
    let components: Vec<String> = run.repos.keys().cloned().collect();
    let pm_extras = run.pm_extras;
    let role_names: Vec<String> = run.s()["roles"]
        .as_object()
        .map(|m| m.keys().cloned().collect())
        .unwrap_or_default();
    let catalog = run.skill_catalog.clone();
    let validate: Validate = Arc::new(move |data: &Value| {
        let mut problems = Vec::new();
        if !components.is_empty() {
            let mut unknown: Vec<String> = strs(&data["components"])
                .into_iter()
                .filter(|c| !components.contains(c))
                .collect();
            unknown.sort();
            unknown.dedup();
            if !unknown.is_empty() {
                problems.push(format!("Komponen tidak terdaftar: {}", unknown.join(", ")));
            }
        }
        if pm_extras {
            let entries = data["role_skills"].as_array().cloned().unwrap_or_default();
            let roles: Vec<String> = entries.iter().map(|e| s_of(e, "role")).collect();
            let distinct: std::collections::HashSet<&String> = roles.iter().collect();
            if roles.iter().any(|r| !role_names.contains(r)) || distinct.len() != roles.len() {
                problems.push("Isi role_skills dengan nama peran terdaftar dan jangan ulangi peran.".into());
            }
            for e in &entries {
                problems.extend(skills::problems(
                    e["skills"].as_array().map_or(&[], Vec::as_slice),
                    &catalog,
                ));
            }
            let journal = s_of(data, "journal_open");
            if journal.trim().is_empty() || journal.chars().count() > 600 {
                problems.push("Tulis catatan mulai berisi lingkup dan target, maksimal 600 karakter.".into());
            }
        }
        problems
    });
    let scope = if !run.repos.is_empty() {
        "Untuk components, pakai nama komponen terdaftar. Awali setiap affected_files dengan nama komponen, misalnya backend/routes/api.php."
    } else if !s_of(&run.s(), "team_pm").is_empty() {
        "Pakai nama backend, web, dan mobile untuk peran khusus bila sesuai, meskipun kodenya dalam satu repo. File tetap relatif terhadap repo."
    } else {
        ""
    };
    let skill_options = if pm_extras {
        let roles = run.s()["roles"]
            .as_object()
            .map(|m| m.keys().cloned().collect::<Vec<_>>().join(", "))
            .unwrap_or_default();
        format!(
            "Pilih skill yang relevan untuk persiapan dan validasi di role_skills. Untuk tiap pilihan isi id dan reason. Skill implementasi dipilih lagi saat pembagian tugas. Daftar kosong boleh. Tulis journal_open untuk log Obsidian dalam bahasa Indonesia. Ringkas lingkup dan target yang direncanakan. Jangan sertakan rahasia atau klaim pekerjaan sudah selesai.\nPeran terdaftar: {roles}\nKatalog skill:\n{}",
            skills::brief(&run.skill_catalog)
        )
    } else {
        String::new()
    };
    let mut extra = Map::new();
    extra.insert("scope".into(), json!(scope));
    extra.insert("skill_options".into(), json!(skill_options));
    planning_part(
        run,
        Part {
            kind: "product",
            name: "product",
            rnd,
            revision,
            enabled: true,
            schema_name: if pm_extras { Some("pm_product") } else { None },
            validate: Some(validate),
            extra,
        },
    )
    .await
}

async fn plan_architecture(run: &Arc<Run>, rnd: &str, revision: &str) -> anyhow::Result<Option<Value>> {
    let product = events::read_json(&planning_file(run, "product", rnd));
    let api = product.as_ref().is_some_and(|p| p["api"] == true);
    let needed = product.as_ref().is_some_and(|p| {
        let comps: std::collections::HashSet<String> = strs(&p["components"]).into_iter().collect();
        p["api"] == true || p["database"] == true || comps.len() > 1
    });
    if api && run.roles_of("architect").is_empty() {
        return Err(stop(
            Status::WaitingDecision,
            "Kontrak API perlu Arsitek. Tambahkan perannya lalu mulai run baru.",
        ));
    }
    let grouped = !run.repos.is_empty();
    let active: Vec<String> = product.as_ref().map(|p| strs(&p["components"])).unwrap_or_default();
    let validate: Validate = Arc::new(move |data: &Value| {
        let endpoints = data["contract"].as_array().cloned().unwrap_or_default();
        let mut problems = contract::errors(&endpoints);
        if grouped {
            let bound: std::collections::BTreeSet<String> = endpoints
                .iter()
                .flat_map(|e| e["bindings"].as_array().cloned().unwrap_or_default())
                .map(|b| s_of(&b, "component"))
                .collect();
            let outside: Vec<&String> = bound.iter().filter(|b| !active.contains(b)).collect();
            if !outside.is_empty() {
                problems.push(format!(
                    "Binding di luar komponen aktif: {}",
                    outside.iter().map(|s| s.as_str()).collect::<Vec<_>>().join(", ")
                ));
            }
            if active.iter().any(|c| c == "backend") && !bound.contains("backend") {
                problems.push("Kontrak perlu binding backend untuk API yang diubah.".into());
            }
            let clients = ["mobile", "web"];
            if active.iter().any(|c| clients.contains(&c.as_str()))
                && !bound.iter().any(|b| clients.contains(&b.as_str()))
            {
                problems.push("Kontrak perlu binding client yang memakai API.".into());
            }
        }
        problems
    });
    let mut extra = Map::new();
    extra.insert("product".into(), p(&planning_file(run, "product", rnd)));
    extra.insert("contract_rules".into(), json!(if api { CONTRACT_RULES } else { "" }));
    planning_part(
        run,
        Part {
            kind: "architect",
            name: "arsitektur",
            rnd,
            revision,
            enabled: needed,
            schema_name: if api { Some("architecture") } else { None },
            validate: if api { Some(validate) } else { None },
            extra,
        },
    )
    .await
}

/// Isi SKILL.md (maksimal 30.000 karakter) untuk dimuat ke prompt.
pub(super) fn skill_text(run: &Run, name: &str) -> String {
    let path = run.cfg.skill_path(name);
    match std::fs::read_to_string(&path) {
        Ok(t) => t.chars().take(30_000).collect(),
        Err(_) => format!(
            "(skill {name} tidak ditemukan di {}; pakai daftar periksa di atas)",
            path.display()
        ),
    }
}

async fn plan_design(run: &Arc<Run>, rnd: &str, revision: &str) -> anyhow::Result<Option<Value>> {
    let product = events::read_json(&planning_file(run, "product", rnd));
    if product.as_ref().is_none_or(|p| p["ui"] != true) || run.roles_of("designer").is_empty() {
        return Ok(None);
    }
    let architecture = planning_file(run, "arsitektur", rnd);
    let guides = if run.pm_extras {
        String::new()
    } else {
        ["antislop-ui", "antislop-layoutmobile", "figma-use"]
            .map(|n| skill_text(run, n))
            .join("\n\n")
    };
    let mut extra = Map::new();
    extra.insert("product".into(), p(&planning_file(run, "product", rnd)));
    extra.insert(
        "architecture".into(),
        if architecture.exists() {
            p(&architecture)
        } else {
            json!("(tidak diperlukan)")
        },
    );
    extra.insert("skills".into(), json!(guides));
    planning_part(
        run,
        Part {
            kind: "designer",
            name: "desain",
            rnd,
            revision,
            enabled: true,
            schema_name: None,
            validate: None,
            extra,
        },
    )
    .await
}

pub(super) async fn stage_product(run: &Arc<Run>) -> anyhow::Result<()> {
    let product = plan_product(run, "0", "").await?;
    if run.pm_extras
        && let Some(prod) = product
    {
        pm_journal(run, "mulai", &[s_of(&prod, "journal_open")])?;
    }
    run.next_stage()
}

pub(super) async fn stage_architecture(run: &Arc<Run>) -> anyhow::Result<()> {
    plan_architecture(run, "0", "").await?;
    run.next_stage()
}

pub(super) async fn stage_design(run: &Arc<Run>) -> anyhow::Result<()> {
    plan_design(run, "0", "").await?;
    run.next_stage()
}

pub(super) async fn stage_plan(run: &Arc<Run>) -> anyhow::Result<()> {
    write_plan(run, "0", "").await?;
    run.next_stage()
}

fn unique_extend(out: &mut Vec<Value>, items: impl IntoIterator<Item = Value>) {
    for it in items {
        if !out.contains(&it) {
            out.push(it);
        }
    }
}

/// Gabungkan hasil PM, Arsitek, dan Desainer menjadi `plan.json`.
pub(super) async fn write_plan(run: &Arc<Run>, rnd: &str, revision: &str) -> anyhow::Result<()> {
    let Some(product) = plan_product(run, rnd, revision).await? else {
        return Err(stop(Status::Refused, "PM tidak menghasilkan rencana."));
    };
    let architecture = plan_architecture(run, rnd, revision).await?;
    let design = plan_design(run, rnd, revision).await?;
    match architecture
        .as_ref()
        .and_then(|a| a["contract"].as_array())
        .filter(|c| !c.is_empty())
    {
        Some(c) => events::write_json(&run.path("contract.json"), &json!({"endpoints": c}))?,
        None => {
            let _ = std::fs::remove_file(run.path("contract.json"));
        }
    }
    let parts: Vec<&Value> = [Some(&product), architecture.as_ref(), design.as_ref()]
        .into_iter()
        .flatten()
        .collect();
    let mut data = json!({"summary": product["summary"], "steps": parts.iter().flat_map(|p| p["steps"].as_array().cloned().unwrap_or_default()).collect::<Vec<_>>()});
    for key in ["affected_files", "done_criteria", "risks"] {
        let mut v = Vec::new();
        unique_extend(
            &mut v,
            parts
                .iter()
                .flat_map(|p| p[key].as_array().cloned().unwrap_or_default()),
        );
        data[key] = json!(v);
    }
    let mut criteria = Vec::new();
    unique_extend(
        &mut criteria,
        product["features"]
            .as_array()
            .cloned()
            .unwrap_or_default()
            .iter()
            .flat_map(|f| f["done_criteria"].as_array().cloned().unwrap_or_default()),
    );
    unique_extend(
        &mut criteria,
        data["done_criteria"].as_array().cloned().unwrap_or_default(),
    );
    data["done_criteria"] = json!(criteria);
    if rnd != "0" {
        for name in ["product", "arsitektur", "desain"] {
            match events::read_json(&planning_file(run, name, rnd)) {
                Some(part) => events::write_json(&run.path(&format!("{name}.json")), &part)?,
                None => {
                    let _ = std::fs::remove_file(run.path(&format!("{name}.json")));
                }
            }
        }
    }
    events::write_json(&run.path("plan.json"), &data)?;
    run.ev(
        "handoff",
        json!({"frm": "tim perencana", "to": "orchestrator", "file": "plan.json", "note": data["summary"]}),
    )?;
    say(&format!("Rencana (tim perencana): {}", s_of(&data, "summary")));
    for (i, st) in data["steps"].as_array().cloned().unwrap_or_default().iter().enumerate() {
        say(&format!("  {}. {}", i + 1, s_of(st, "title")));
    }
    if run.get("mode") == "plan" {
        say(&format!("Rencana lengkap: {}", run.path("plan.json").display()));
    }
    Ok(())
}

pub(super) fn focus_note(run: &Run, role: &str) -> String {
    let focus = s_of(&run.s()["roles"][role], "focus");
    let focus = if focus.is_empty() {
        "(tidak diisi)".to_string()
    } else {
        focus
    };
    format!("\nFokus khusus peran `{role}`: {focus}\n")
}

pub(super) async fn stage_critique(run: &Arc<Run>) -> anyhow::Result<()> {
    let critics = run.roles_of("critic");
    let mut n = run.get("plan_round").as_i64().unwrap_or(0);
    while !critics.is_empty() && n < run.cfg.plan_rounds {
        run.ev("handoff", json!({"frm": "orchestrator", "to": "kritikus", "file": "plan.json", "note": format!("{} kritikus membaca draf rencana", critics.len())}))?;
        let draft = run.path(&format!("plan-draft-r{n}.json"));
        events::write_json(&draft, &events::read_json(&run.path("plan.json")).unwrap_or_default())?;
        let mut base = Map::new();
        base.insert("feature".into(), run.get("feature"));
        base.insert("repo".into(), p(&run.repo));
        base.insert("plan".into(), p(&draft));
        base.insert("context".into(), p(&run.path("context.md")));
        let calls = critics
            .iter()
            .map(|r| {
                let mut v = base.clone();
                v.insert("focus".into(), json!(focus_note(run, r)));
                (r.clone(), n.to_string(), v)
            })
            .collect();
        let mut results = run.call_many(calls).await?;
        let ctx = norm(&std::fs::read_to_string(run.path("context.md")).unwrap_or_default());
        for (_, d, _) in &mut results {
            if let Some(points) = d["points"].as_array_mut() {
                for pt in points {
                    let ev = s_of(pt, "evidence");
                    if !ev.is_empty() && !ctx.contains(&norm(&ev)) {
                        pt["point"] = json!(format!("[kutipan tidak ada di konteks] {}", s_of(pt, "point")));
                    }
                }
            }
        }
        let revise = results.iter().any(|(_, d, _)| d["verdict"] == "revise");
        let critiques: Vec<Value> = results
            .iter()
            .map(|(r, d, a)| {
                let mut c = json!({"role": r, "agent": a});
                if let (Some(o), Some(m)) = (c.as_object_mut(), d.as_object()) {
                    o.extend(m.clone());
                }
                c
            })
            .collect();
        let merged = json!({"verdict": if revise { "revise" } else { "ok" }, "critiques": critiques});
        events::write_json(&run.path(&format!("critique-r{n}.json")), &merged)?;
        events::write_json(&run.path("critique.json"), &merged)?;
        for (r, d, a) in &results {
            run.ev("handoff", json!({"frm": format!("{r} ({a})"), "to": "orchestrator", "file": run.output_file(r, &n.to_string(), a), "note": format!("{}: {}", s_of(d, "verdict"), s_of(d, "summary"))}))?;
            say(&format!(
                "Kritik {r} ({a}): {}, {} poin. {}",
                s_of(d, "verdict"),
                d["points"].as_array().map_or(0, Vec::len),
                s_of(d, "summary")
            ));
        }
        if !revise {
            break;
        }
        let pm = run.roles_of("product").first().cloned().unwrap_or_default();
        run.ev(
            "handoff",
            json!({"frm": "kritikus", "to": pm, "file": format!("critique-r{n}.json"), "note": "susun rencana final"}),
        )?;
        let note = format!(
            "\nIni revisi rencana putaran {}. Draf sebelumnya: {}. Kritik dari agen lain: {}. Baca keduanya dan cek ke kode. Ambil masukan yang benar, abaikan yang tidak sesuai kode, lalu tulis rencana final yang lengkap (bukan hanya perubahannya). Masukan yang sengaja tidak diambil tulis di `risks` beserta alasannya.\n",
            n + 1,
            draft.display(),
            run.path(&format!("critique-r{n}.json")).display()
        );
        write_plan(run, &(n + 1).to_string(), &note).await?;
        n += 1;
        run.update(|s| s["plan_round"] = json!(n))?;
    }
    run.next_stage()
}

pub(super) fn stage_approve(run: &Arc<Run>) -> anyhow::Result<()> {
    if run.get("auto") == true || run.get("approved") == true {
        return run.next_stage();
    }
    if std::io::stdin().is_terminal() {
        print!("Setujui rencana dan lanjut implementasi? [y/N] ");
        let _ = std::io::stdout().flush();
        let mut line = String::new();
        let _ = std::io::stdin().lock().read_line(&mut line);
        if line.trim().eq_ignore_ascii_case("y") {
            return run.next_stage();
        }
        return Err(stop(Status::Cancelled, "Rencana tidak disetujui. Run dihentikan."));
    }
    Err(stop(
        Status::WaitingApproval,
        format!(
            "Menunggu persetujuan rencana ({}). Lanjutkan: tim-ai resume {}",
            run.path("plan.json").display(),
            run.id()
        ),
    ))
}

/// Peran perencana yang sudah menghasilkan bagian rencana.
pub(super) fn planning_roles(run: &Run) -> Vec<String> {
    [
        ("product", "product"),
        ("architect", "arsitektur"),
        ("designer", "desain"),
    ]
    .iter()
    .filter_map(|(kind, file)| {
        run.roles_of(kind)
            .first()
            .cloned()
            .filter(|_| run.path(&format!("{file}.json")).exists())
    })
    .collect()
}

/// Ulangi perencanaan setelah Tech Lead mengembalikan kerja ke salah satu perencana.
pub(super) async fn revise_planning(run: &Arc<Run>, target: &str, rnd: i64) -> anyhow::Result<()> {
    let tag = format!("review{rnd}");
    for (kind, name) in [
        ("product", "product"),
        ("architect", "arsitektur"),
        ("designer", "desain"),
    ] {
        if run.roles_of(kind).iter().any(|r| r == target) {
            break;
        }
        if let Some(data) = events::read_json(&run.path(&format!("{name}.json")))
            && !planning_file(run, name, &tag).exists()
        {
            events::write_json(&planning_file(run, name, &tag), &data)?;
        }
    }
    let note = format!(
        "Perbaiki temuan untuk peranmu di {}. Baca rencana sebelumnya di {} dan pertahankan cakupan yang disetujui.",
        run.path("review.json").display(),
        run.path("plan.json").display()
    );
    write_plan(run, &tag, &note).await?;
    run.update(|s| s["planning_revision"] = json!(rnd))
}
