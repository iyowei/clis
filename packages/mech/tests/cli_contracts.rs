use std::path::Path;
use std::process::Command;

use serde_json::Value;

const BIN: &str = env!("CARGO_BIN_EXE_mech");

fn contains_cjk(s: &str) -> bool {
    s.chars().any(|c| ('\u{4e00}'..='\u{9fff}').contains(&c))
}

fn run_isolated(args: &[&str], home: &Path, extra_env: &[(&str, &str)]) -> (i32, String, String) {
    let mut cmd = Command::new(BIN);
    cmd.args(args)
        .env_remove("CLIS_LANG")
        .env_remove("MECH_LANG")
        .env_remove("MECH_CACHE_TTL")
        .env_remove("MECH_CACHE_MAX_MB")
        .env_remove("MECH_CACHE_DIR")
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
    let out = cmd.output().expect("spawn mech");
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

#[test]
fn cli_e2e_tolerance_kinematics_retention_and_fea() {
    let td = tempfile::tempdir().unwrap();
    let home = td.path();

    // 1. Tolerance stackup (linear WC/RSS)
    let stack_in = td.path().join("stackup.json");
    std::fs::write(
        &stack_in,
        r#"{"contributors":[{"name":"housing","nominal_mm":10.0,"plus_mm":0.15,"minus_mm":0.15,"sign":1},{"name":"shaft","nominal_mm":9.4,"plus_mm":0.10,"minus_mm":0.10,"sign":-1}],"lsl":0.1,"usl":1.2}"#,
    )
    .unwrap();
    let (rc, out, err) = run_isolated(
        &[
            "tolerance",
            "stackup",
            "-i",
            stack_in.to_str().unwrap(),
            "--json",
        ],
        home,
        &[],
    );
    assert_eq!(rc, 0, "err={err}");
    let v: Value = serde_json::from_str(&out).unwrap();
    assert_eq!(v["ok"], true);
    assert_eq!(v["result"]["wc_passed"], true);

    // 2. Tolerance Monte Carlo determinism across -j 1 vs -j 4
    let mc_in = td.path().join("mc.json");
    std::fs::write(
        &mc_in,
        r#"{"contributors":[{"name":"a","nominal_mm":0.5,"plus_mm":0.15,"minus_mm":0.15,"sign":1,"dist_kind":"normal"},{"name":"b","nominal_mm":0.2,"plus_mm":0.09,"minus_mm":0.09,"sign":-1,"dist_kind":"normal"}],"lsl":0.05,"usl":0.65,"n_samples":5000,"seed":42}"#,
    )
    .unwrap();
    let (r1, o1, e1) = run_isolated(
        &[
            "tolerance",
            "montecarlo",
            "-i",
            mc_in.to_str().unwrap(),
            "-j",
            "1",
            "--json",
        ],
        home,
        &[],
    );
    let (r4, o4, e4) = run_isolated(
        &[
            "tolerance",
            "montecarlo",
            "-i",
            mc_in.to_str().unwrap(),
            "-j",
            "4",
            "--json",
        ],
        home,
        &[],
    );
    assert_eq!(r1, 0, "e1={e1}");
    assert_eq!(r4, 0, "e4={e4}");
    assert_eq!(
        o1, o4,
        "Monte Carlo must be bit-identical across thread counts"
    );

    // 3. GUM uncertainty / TUR
    let unc_in = td.path().join("unc.json");
    std::fs::write(
        &unc_in,
        r#"{"tolerance_band_mm":0.4,"resolution_mm":0.01,"accuracy_mm":0.02,"repeatability_std_mm":0.005,"k_coverage":2.0,"min_tur":4.0}"#,
    )
    .unwrap();
    let (rc, out, err) = run_isolated(
        &[
            "tolerance",
            "uncertainty",
            "-i",
            unc_in.to_str().unwrap(),
            "--json",
        ],
        home,
        &[],
    );
    assert_eq!(rc, 0, "err={err}");
    let v: Value = serde_json::from_str(&out).unwrap();
    assert_eq!(v["result"]["passed"], true);

    // 4. Kinematics 3-2-1 DOF
    let dof_in = td.path().join("dof.json");
    std::fs::write(
        &dof_in,
        r#"{"contacts":[{"x":0,"y":0,"z":0,"nx":0,"ny":0,"nz":1,"kind":"point_contact"},{"x":10,"y":0,"z":0,"nx":0,"ny":0,"nz":1,"kind":"point_contact"},{"x":0,"y":10,"z":0,"nx":0,"ny":0,"nz":1,"kind":"point_contact"},{"x":0,"y":0,"z":5,"nx":0,"ny":1,"nz":0,"kind":"point_contact"},{"x":10,"y":0,"z":5,"nx":0,"ny":1,"nz":0,"kind":"point_contact"},{"x":0,"y":5,"z":5,"nx":1,"ny":0,"nz":0,"kind":"point_contact"}]}"#,
    )
    .unwrap();
    let (rc, out, err) = run_isolated(
        &[
            "kinematics",
            "dof",
            "-i",
            dof_in.to_str().unwrap(),
            "--json",
        ],
        home,
        &[],
    );
    assert_eq!(rc, 0, "err={err}");
    let v: Value = serde_json::from_str(&out).unwrap();
    assert_eq!(v["result"]["rank"], 6);
    assert_eq!(v["result"]["free_dof"], 0);

    // 5. Retention fastener audit
    let fast_in = td.path().join("fast.json");
    std::fs::write(
        &fast_in,
        r#"{"nominal_d_mm":3.0,"insert_od_mm":4.6,"insert_length_mm":4.0,"material_id":"PETG-CF","strict_stock":true,"axial_load_n":60.0,"shear_load_n":20.0}"#,
    )
    .unwrap();
    let (rc, out, err) = run_isolated(
        &[
            "retention",
            "fastener",
            "-i",
            fast_in.to_str().unwrap(),
            "--json",
        ],
        home,
        &[],
    );
    assert_eq!(rc, 0, "err={err}");
    let v: Value = serde_json::from_str(&out).unwrap();
    assert_eq!(v["result"]["passed"], true);
}
