use std::path::Path;
use std::process::Command;

use serde_json::Value;

const BIN: &str = env!("CARGO_BIN_EXE_msh");

fn contains_cjk(s: &str) -> bool {
    s.chars().any(|c| ('\u{4e00}'..='\u{9fff}').contains(&c))
}

fn run_isolated(args: &[&str], home: &Path, extra_env: &[(&str, &str)]) -> (i32, String, String) {
    let mut cmd = Command::new(BIN);
    cmd.args(args)
        .env_remove("CLIS_LANG")
        .env_remove("MSH_LANG")
        .env_remove("MSH_CACHE_TTL")
        .env_remove("MSH_CACHE_MAX_MB")
        .env_remove("MSH_CACHE_DIR")
        .env("HOME", home)
        .env("USERPROFILE", home)
        .env("XDG_CONFIG_HOME", home.join(".config"))
        .env("XDG_CACHE_HOME", home.join(".cache"))
        .env("APPDATA", home.join("AppData").join("Roaming"))
        .env("LOCALAPPDATA", home.join("AppData").join("Local"))
        .env("NO_COLOR", "1")
        .env("TERM", "dumb")
        .env("LC_ALL", "C");
    for (k, v) in extra_env {
        cmd.env(k, v);
    }
    let out = cmd.output().expect("spawn msh");
    (
        out.status.code().unwrap_or(-1),
        String::from_utf8_lossy(&out.stdout).into_owned(),
        String::from_utf8_lossy(&out.stderr).into_owned(),
    )
}

#[test]
fn cli_contracts_version_help_doctor_cache_lang_and_errors() {
    let td = tempfile::tempdir().unwrap();
    let home = td.path();

    // 1. Version symmetry & JSON
    let (rc1, v1, e1) = run_isolated(&["--version"], home, &[]);
    let (rc2, v2, e2) = run_isolated(&["-V"], home, &[]);
    assert_eq!(rc1, 0);
    assert_eq!(rc2, 0);
    assert!(e1.is_empty() && e2.is_empty());
    assert_eq!(v1.trim(), env!("CARGO_PKG_VERSION"));
    assert_eq!(v1, v2);

    let (rc, vj, _) = run_isolated(&["--version", "--json"], home, &[]);
    assert_eq!(rc, 0);
    let parsed: Value = serde_json::from_str(&vj).unwrap();
    assert_eq!(parsed["ok"], true);
    assert_eq!(parsed["version"], env!("CARGO_PKG_VERSION"));

    // 2. Help symmetry, zero ANSI under NO_COLOR, zero CJK under --lang en
    for lang in ["zh", "en"] {
        let (r1, h1, se1) = run_isolated(&["--help", "--lang", lang], home, &[]);
        let (r2, h2, se2) = run_isolated(&["-h", "--lang", lang], home, &[]);
        assert_eq!(r1, 0);
        assert_eq!(r2, 0);
        assert!(se1.is_empty() && se2.is_empty());
        assert_eq!(h1, h2);
        assert!(!h1.contains('\x1b'), "ANSI leaked under NO_COLOR=1");
        assert!(h1.contains("--json"));
        if lang == "en" {
            assert!(!contains_cjk(&h1), "CJK leaked in EN help");
        }
    }

    // 3. Doctor uses plain human language (no compiler attributes or internal jargon)
    for lang in ["zh", "en"] {
        let (rc, out, _) = run_isolated(&["doctor", "--lang", lang], home, &[]);
        assert_eq!(rc, 0);
        assert!(!out.contains("forbid(unsafe_code)"));
        assert!(!out.contains("Stage-1"));
        assert!(!out.contains("fail-closed"));
        if lang == "zh" {
            assert!(out.contains("核"), "ZH doctor missing 核:\n{out}");
            assert!(
                !out.contains("cores"),
                "ZH doctor leaked English 'cores':\n{out}"
            );
        } else {
            assert!(!contains_cjk(&out), "CJK leaked in EN doctor");
        }
    }
    let (rc_j0, doc0, _) =
        run_isolated(&["doctor", "-j", "0", "--json", "--lang", "en"], home, &[]);
    let (rc_j1, doc1, _) =
        run_isolated(&["doctor", "-j", "1", "--json", "--lang", "en"], home, &[]);
    assert_eq!(rc_j0, 0);
    assert_eq!(rc_j1, 0);
    assert_eq!(doc0, doc1, "-j 0 and -j 1 must be deterministic");

    // 4. Bounded cache TTL & clean
    let (rc, out, _) = run_isolated(
        &["cache", "ttl", "14d", "--json", "--lang", "en"],
        home,
        &[],
    );
    assert_eq!(rc, 0);
    let t: Value = serde_json::from_str(&out).unwrap();
    assert_eq!(t["ttl_secs"], 14 * 86_400);

    let (rc, out, _) = run_isolated(
        &["cache", "ttl", "12小时", "--json", "--lang", "zh"],
        home,
        &[],
    );
    assert_eq!(rc, 0);
    let t2: Value = serde_json::from_str(&out).unwrap();
    assert_eq!(t2["ttl_secs"], 12 * 3_600);

    // Zero duration with unit must fail rather than silently disabling expiration
    let (rc_z, _, err_z) = run_isolated(&["cache", "ttl", "0s", "--lang", "en"], home, &[]);
    assert_ne!(rc_z, 0);
    assert!(!err_z.contains("error[INVALID_ARGUMENT]"));

    // Unlimited size cap must render "unlimited" instead of "0 MB"
    let (rc_u, out_u, _) = run_isolated(&["cache", "max-size", "0", "--lang", "en"], home, &[]);
    assert_eq!(rc_u, 0);
    assert!(out_u.contains("unlimited") && !out_u.contains("0 MB"));

    // Unknown cache clean flag must fail cleanly
    let (rc_b, _, _) = run_isolated(&["cache", "clean", "--typo"], home, &[]);
    assert_ne!(rc_b, 0);

    // 5. Unknown command/flag structured JSON error
    let (rc, out, err) = run_isolated(&["--unknown-flag", "--json", "--lang", "en"], home, &[]);
    assert_ne!(rc, 0);
    assert!(out.is_empty());
    let ej: Value = serde_json::from_str(&err).unwrap();
    assert_eq!(ej["ok"], false);
    assert_eq!(ej["error"]["code"], "INVALID_ARGUMENT");
    assert!(!contains_cjk(&err));
}

fn make_box_stl(x0: f32, x1: f32, y0: f32, y1: f32, z0: f32, z1: f32) -> Vec<u8> {
    let v = [
        [x0, y0, z0],
        [x1, y0, z0],
        [x1, y1, z0],
        [x0, y1, z0],
        [x0, y0, z1],
        [x1, y0, z1],
        [x1, y1, z1],
        [x0, y1, z1],
    ];
    let idx = [
        (0, 2, 1),
        (0, 3, 2),
        (4, 5, 6),
        (4, 6, 7),
        (0, 1, 5),
        (0, 5, 4),
        (1, 2, 6),
        (1, 6, 5),
        (2, 3, 7),
        (2, 7, 6),
        (3, 0, 4),
        (3, 4, 7),
    ];
    let tris: Vec<_> = idx.iter().map(|&(a, b, c)| (v[a], v[b], v[c])).collect();
    msh::kernels::geom_common::encode_binary_stl(&tris)
}

#[test]
fn cli_e2e_inspect_wall_clearance_sdf_fit_repair_and_serve() {
    use std::io::{Read, Write};
    use std::process::Stdio;

    let td = tempfile::tempdir().unwrap();
    let home = td.path();
    let box_a = td.path().join("box_a.stl");
    let box_b = td.path().join("box_b.stl");
    std::fs::write(&box_a, make_box_stl(0.0, 10.0, 0.0, 10.0, 0.0, 10.0)).unwrap();
    std::fs::write(&box_b, make_box_stl(12.0, 22.0, 0.0, 10.0, 0.0, 10.0)).unwrap();

    // 1. Inspect watertight + overhang
    let (rc, out, err) = run_isolated(
        &["inspect", box_a.to_str().unwrap(), "--overhang", "--json"],
        home,
        &[],
    );
    assert_eq!(rc, 0, "err={err}");
    let v: Value = serde_json::from_str(&out).unwrap();
    assert_eq!(v["manifold"]["is_watertight"], true);
    assert_eq!(v["manifold"]["triangle_count"], 12);

    // 2. Wall thickness
    let (rc, out, err) = run_isolated(&["wall", box_a.to_str().unwrap(), "--json"], home, &[]);
    assert_eq!(rc, 0, "err={err}");
    let v: Value = serde_json::from_str(&out).unwrap();
    assert!((v["wall"]["min_mm"].as_f64().unwrap() - 10.0).abs() < 0.05);

    // 3. Clearance (2mm gap: >1.5 true, >2.5 false)
    let (rc, out, err) = run_isolated(
        &[
            "clearance",
            box_a.to_str().unwrap(),
            box_b.to_str().unwrap(),
            "--threshold",
            "1.5",
            "--json",
        ],
        home,
        &[],
    );
    assert_eq!(rc, 0, "err={err}");
    let v: Value = serde_json::from_str(&out).unwrap();
    assert_eq!(v["disjoint_gt_threshold"], true);

    let (rc, out, err) = run_isolated(
        &[
            "clearance",
            box_a.to_str().unwrap(),
            box_b.to_str().unwrap(),
            "--threshold",
            "2.5",
            "--json",
        ],
        home,
        &[],
    );
    assert_eq!(rc, 0, "err={err}");
    let v: Value = serde_json::from_str(&out).unwrap();
    assert_eq!(v["disjoint_gt_threshold"], false);

    // 4. SDF query
    let pts_json = td.path().join("pts.json");
    std::fs::write(&pts_json, r#"{"points":[[12.0,5.0,5.0],[5.0,5.0,5.0]]}"#).unwrap();
    let (rc, out, err) = run_isolated(
        &[
            "sdf",
            box_a.to_str().unwrap(),
            "-i",
            pts_json.to_str().unwrap(),
            "--json",
        ],
        home,
        &[],
    );
    assert_eq!(rc, 0, "err={err}");
    let v: Value = serde_json::from_str(&out).unwrap();
    let sdf = v["sdf_mm"].as_array().unwrap();
    assert!((sdf[0].as_f64().unwrap() - 2.0).abs() < 1e-4);
    assert!((sdf[1].as_f64().unwrap() + 5.0).abs() < 1e-4);

    // 5. Repair STL -> output STL
    let rep_out = td.path().join("repaired.stl");
    let (rc, out, err) = run_isolated(
        &[
            "repair",
            box_a.to_str().unwrap(),
            "-o",
            rep_out.to_str().unwrap(),
            "--json",
        ],
        home,
        &[],
    );
    assert_eq!(rc, 0, "err={err}");
    let v: Value = serde_json::from_str(&out).unwrap();
    assert_eq!(v["triangles"], 12);
    assert!(rep_out.is_file());

    // 6. Persistent binary RPC `msh serve`
    let mut child = Command::new(BIN)
        .arg("serve")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .expect("spawn msh serve");
    let mut stdin = child.stdin.take().unwrap();
    let mut stdout = child.stdout.take().unwrap();

    let req = br#"{"op":"ping"}"#;
    stdin.write_all(&(req.len() as u32).to_le_bytes()).unwrap();
    stdin.write_all(req).unwrap();
    stdin.write_all(&0u32.to_le_bytes()).unwrap();
    stdin.flush().unwrap();

    let mut lb = [0u8; 4];
    stdout.read_exact(&mut lb).unwrap();
    let mlen = u32::from_le_bytes(lb) as usize;
    let mut mbuf = vec![0u8; mlen];
    stdout.read_exact(&mut mbuf).unwrap();
    let v: Value = serde_json::from_slice(&mbuf).unwrap();
    assert_eq!(v["ok"], true);
    assert_eq!(v["result"]["pong"], true);

    let st = child.wait().unwrap();
    assert!(st.success());
}
