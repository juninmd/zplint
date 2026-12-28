//! Detectors sourced from web research (see docs/KNOWLEDGE.md).
//! All rules here are on by default and can be turned off via `rules.disable`.

use crate::config::RulesConfig;
use crate::engine::{enclosing_function_name, extract_call_args, iss};
use crate::rules::*;
use regex::Regex;
use std::cell::LazyCell;
use std::collections::HashSet;
use std::sync::LazyLock;

static RE_ELSE_PAREN: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"\belse\s*\(").unwrap());
static RE_STR_COMPARE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r#"[=!]=\s*""#).unwrap());
static RE_TASK_INT: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"\bset_task\s*\(\s*(\d+)\s*,").unwrap());
static RE_PEV_FLOAT_INT: LazyLock<Regex> = LazyLock::new(|| {
    // literal 0 is exempt: its bit pattern equals 0.0
    Regex::new(r"\bset_pev\s*\(\s*[^,]+,\s*pev_(health|gravity|maxspeed|speed|dmg|takedamage|animtime|framerate|scale|renderamt|frame|fuser[1-4])\s*,\s*-?0*[1-9]\d*\s*\)").unwrap()
});
static RE_CS_INT_FLOAT: LazyLock<Regex> = LazyLock::new(|| {
    // cstrike.inc single-arg Float: setters; literal 0 is exempt (bit-identical to 0.0)
    Regex::new(r"\bcs_set_(?:user_lastactivity|hostage_lastuse|hostage_nextuse|c4_explode_time)\s*\(\s*[^,]+,\s*-?0*[1-9]\d*\s*\)").unwrap()
});
static RE_FUN_INT_FLOAT: LazyLock<Regex> = LazyLock::new(|| {
    // fun.inc: set_user_maxspeed(index, Float:speed)/set_user_gravity(index, Float:gravity).
    // Heavily used in ZP class scripts; literal 0 is exempt (bit-identical to 0.0).
    Regex::new(r"\bset_user_(?:maxspeed|gravity)\s*\(\s*[^,]+,\s*-?0*[1-9]\d*\s*\)").unwrap()
});
static RE_INT_NATIVE_FLOAT: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"\b(set_user_health|set_user_armor|set_user_frags|cs_set_user_money|zp_ammopacks_set)\s*\(\s*[^,]+,\s*-?\d+\.\d+").unwrap()
});
#[derive(Clone, Copy, PartialEq)]
enum EfType {
    /// Float scalar (HLSDK `float`) - a bare int literal here is bit-reinterpreted as ~1e-44/1e-43.
    F,
    /// Int/entity/bool/byte/ushort scalar - a float literal here is bit-reinterpreted as a huge int.
    I,
}

/// Positional parameter types for EngFunc_* selectors, taken verbatim from the HLSDK
/// signatures documented in amxmodx's fakemeta_const.inc. Index 0 = first real parameter
/// (i.e. engfunc() call arg index 1, right after the EngFunc_X selector). `None` = vector/
/// string/handle argument - never a bare literal in practice, so left unchecked.
static ENGFUNC_PARAM_TYPES: &[(&str, &[Option<EfType>])] = &[
    ("EngFunc_WalkMove", &[Some(EfType::I), Some(EfType::F), Some(EfType::F), Some(EfType::I)]),
    ("EngFunc_MoveToOrigin", &[Some(EfType::I), None, Some(EfType::F), Some(EfType::I)]),
    ("EngFunc_TraceLine", &[None, None, Some(EfType::I), Some(EfType::I), Some(EfType::I)]),
    ("EngFunc_TraceHull", &[None, None, Some(EfType::I), Some(EfType::I), Some(EfType::I), Some(EfType::I)]),
    ("EngFunc_TraceModel", &[None, None, Some(EfType::I), Some(EfType::I), Some(EfType::I)]),
    ("EngFunc_TraceSphere", &[None, None, Some(EfType::I), Some(EfType::F), Some(EfType::I), Some(EfType::I)]),
    ("EngFunc_TraceMonsterHull", &[Some(EfType::I), None, None, Some(EfType::I), Some(EfType::I), Some(EfType::I)]),
    ("EngFunc_GetAimVector", &[Some(EfType::I), Some(EfType::F), None]),
    ("EngFunc_EmitSound", &[Some(EfType::I), Some(EfType::I), None, Some(EfType::F), Some(EfType::F), Some(EfType::I), Some(EfType::I)]),
    ("EngFunc_EmitAmbientSound", &[Some(EfType::I), None, None, Some(EfType::F), Some(EfType::F), Some(EfType::I), Some(EfType::I)]),
    ("EngFunc_ParticleEffect", &[None, None, Some(EfType::F), Some(EfType::F)]),
    ("EngFunc_SetClientMaxspeed", &[Some(EfType::I), Some(EfType::F)]),
    ("EngFunc_AnimationAutomove", &[Some(EfType::I), Some(EfType::F)]),
    ("EngFunc_CrosshairAngle", &[Some(EfType::I), Some(EfType::F), Some(EfType::F)]),
    ("EngFunc_FadeClientVolume", &[Some(EfType::I), Some(EfType::I), Some(EfType::I), Some(EfType::I), Some(EfType::I)]),
    ("EngFunc_RunPlayerMove", &[Some(EfType::I), None, Some(EfType::F), Some(EfType::F), Some(EfType::F), Some(EfType::I), Some(EfType::I), Some(EfType::I)]),
    ("EngFunc_StaticDecal", &[None, Some(EfType::I), Some(EfType::I), Some(EfType::I)]),
    ("EngFunc_BuildSoundMsg", &[Some(EfType::I), Some(EfType::I), None, Some(EfType::F), Some(EfType::F), Some(EfType::I), Some(EfType::I), Some(EfType::I), Some(EfType::I), None, Some(EfType::I)]),
    ("EngFunc_PlaybackEvent", &[Some(EfType::I), Some(EfType::I), Some(EfType::I), Some(EfType::F), None, None, Some(EfType::F), Some(EfType::F), Some(EfType::I), Some(EfType::I), Some(EfType::I), Some(EfType::I)]),
    ("EngFunc_MessageBegin", &[Some(EfType::I), Some(EfType::I), None, Some(EfType::I)]),
    ("EngFunc_WriteCoord", &[Some(EfType::F)]),
    ("EngFunc_WriteAngle", &[Some(EfType::F)]),
    ("EngFunc_WriteByte", &[Some(EfType::I)]),
    ("EngFunc_WriteChar", &[Some(EfType::I)]),
    ("EngFunc_WriteShort", &[Some(EfType::I)]),
    ("EngFunc_WriteLong", &[Some(EfType::I)]),
    ("EngFunc_WriteEntity", &[Some(EfType::I)]),
];
static RE_INT_LITERAL: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^-?\d+$").unwrap());
static RE_FLOAT_LITERAL: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^-?\d+\.\d+$").unwrap());

/// Natives whose length parameter is a MAX-CHARS count, as `(native, buffer arg, length arg)`
/// zero-based argument indices. string.inc states the contract for all of them: "all string
/// functions which take in a writable buffer and maximum length should NOT have the null
/// terminator INCLUDED in the length. This means that this is valid: copy(string,
/// charsmax(string), ...)". amxmodx/string.cpp's `set_amxstring` confirms it writes max+1
/// cells (`while (max-- && *source) *dest++ = ...; *dest = 0;`).
/// Cell-count natives (ArrayGetArray, get_array, ArraySetArray, ...) are deliberately ABSENT:
/// their size parameter counts cells, so `sizeof` is the correct form there.
static CHARS_LEN_NATIVES: &[(&str, usize, usize)] = &[
    ("get_user_name", 1, 2), ("get_user_authid", 1, 2), ("get_user_ip", 1, 2),
    ("get_user_team", 1, 2), ("get_user_info", 2, 3), ("get_weaponname", 1, 2),
    ("cs_get_user_model", 1, 2),
    ("copy", 0, 1), ("copyc", 0, 1), ("strcat", 0, 2), ("replace", 0, 1),
    ("format", 0, 1), ("formatex", 0, 1), ("vformat", 0, 1), ("num_to_str", 1, 2),
    ("get_cvar_string", 1, 2), ("get_pcvar_string", 1, 2), ("get_localinfo", 1, 2),
    ("read_argv", 1, 2), ("read_args", 0, 1), ("get_msg_arg_string", 1, 2),
    ("ArrayGetString", 2, 3), ("TrieGetString", 2, 3),
    ("get_mapname", 0, 1), ("get_configsdir", 0, 1), ("get_time", 1, 2), ("fgets", 1, 2),
];

/// Every `sizeof` used as the max-chars length of the very buffer it measures, as
/// `(native, buffer name, verbatim sizeof argument)`. Shared with `fix.rs`, which rewrites
/// the sizeof to charsmax.
pub(crate) fn sizeof_len_sites(line: &str) -> Vec<(&'static str, String, String)> {
    let mut out = Vec::new();
    for &(native, buf_idx, len_idx) in CHARS_LEN_NATIVES {
        for args in extract_call_args(line, native) {
            let (Some(buf), Some(len)) = (args.get(buf_idx), args.get(len_idx)) else { continue };
            let buf = buf.trim();
            let len = len.trim();
            if !RE_IDENT_ONLY.is_match(buf) { continue; }
            // `sizeof buf` / `sizeof(buf)` measuring the buffer of THIS call - a different
            // array's sizeof (a row count, an unrelated table) is not a length bug.
            let Some(rest) = len.strip_prefix("sizeof") else { continue };
            let measured = rest.trim().trim_start_matches('(').trim_end_matches(')').trim();
            if measured != buf { continue; }
            out.push((native, buf.to_string(), len.to_string()));
        }
    }
    out
}

/// For every line, the parameter list(s) of the function that line belongs to. Conditional
/// branches (`#if`/`#else`) restart from the same brace depth, so two alternative headers that
/// share one closing brace do not leave the rest of the file "inside" the first function.
pub(crate) fn enclosing_param_lists(lines: &[&str], esc: char) -> Vec<String> {
    let mut out = Vec::with_capacity(lines.len());
    let mut branches: Vec<i32> = Vec::new();
    let (mut braces, mut parens) = (0i32, 0i32);
    let mut header = String::new();
    for line in lines {
        let san = sanitize_line(line, esc).0;
        let directive = san.trim_start();
        if directive.starts_with('#') {
            if directive.starts_with("#if") {
                branches.push(braces);
            } else if directive.starts_with("#else") {
                braces = branches.last().copied().unwrap_or(braces);
            } else if directive.starts_with("#endif") {
                branches.pop();
            }
            out.push(header.clone());
            continue;
        }
        if braces == 0 && parens == 0 && RE_DECL_KEYWORD.is_match(&san) {
            header.clear();
        }
        let mut seen = header.clone();
        for c in san.chars() {
            match c {
                '{' => braces += 1,
                '}' => {
                    braces = (braces - 1).max(0);
                    if braces == 0 { header.clear(); }
                }
                _ if braces > 0 => {}
                '(' => parens += 1,
                ')' => {
                    parens = (parens - 1).max(0);
                    // Keeps the last parameter of one list apart from the next list.
                    header.push(',');
                    seen.push(',');
                }
                ';' if parens == 0 => header.clear(),
                _ if parens > 0 => {
                    header.push(c);
                    seen.push(c);
                }
                _ => {}
            }
        }
        if parens > 0 {
            header.push(' ');
        }
        out.push(seen);
    }
    out
}

/// True when `params` declares `name[]`. Pawn cannot know the size of such an array: `sizeof` is
/// 0 inside the function, so `charsmax(name)` is -1 and must never be offered as the length.
pub(crate) fn is_unsized_param(params: &str, name: &str) -> bool {
    params.split(',').any(|p| {
        let p = p.split('=').next().unwrap_or("").trim_end();
        let Some(p) = p.strip_suffix(']').and_then(|p| p.trim_end().strip_suffix('[')) else {
            return false;
        };
        let p = p.trim_end();
        p.strip_suffix(name)
            .is_some_and(|rest| !rest.ends_with(|c: char| c.is_ascii_alphanumeric() || c == '_'))
    })
}

/// Names of functions in this file whose own body validates an entity. Plugins routinely wrap
/// the check in a local helper (`bool:Valid(ent) { return ent > 0 && pev_valid(ent) }`), and a
/// caller of one of those is just as guarded as a caller of `pev_valid` itself.
fn validator_functions(sanitized: &[(String, bool)]) -> HashSet<String> {
    let mut out = HashSet::new();
    let mut depth = 0i32;
    let mut current: Option<String> = None;
    for (i, (san, _)) in sanitized.iter().enumerate() {
        let before = depth;
        depth += san.matches('{').count() as i32 - san.matches('}').count() as i32;
        if before == 0 && depth > 0 {
            let header = if RE_FUNC_HEADER.is_match(san) { Some(san.as_str()) } else {
                sanitized[..i].iter().rev().map(|(s, _)| s.as_str()).find(|s| !s.trim().is_empty())
            };
            current = header
                .filter(|h| !RE_STMT_KEYWORD.is_match(h))
                .and_then(|h| RE_FUNC_HEADER.captures(h))
                .map(|c| c.get(1).unwrap().as_str().to_string());
            continue;
        }
        if before >= 1 && let Some(name) = &current && RE_ENTITY_VALIDITY_GUARD.is_match(san) {
            out.insert(name.clone());
            current = None;
        }
        if before > 0 && depth == 0 { current = None; }
    }
    out
}

/// True if EVERY exit of `body` is `return <value>` at the function's own brace level - i.e.
/// the caller gets `value` on every call. `body` starts at the function header, so its own
/// statements sit at depth 1. Any nested return (an `if (...) return PLUGIN_CONTINUE` guard,
/// the shape official plugins like adminchat.sma use), any braceless guard on the same line,
/// and any other top-level return value all make it conditional.
fn returns_unconditionally(body: &str, value: &str) -> bool {
    let mut depth = 0i32;
    let mut unconditional = false;
    for line in body.lines() {
        let before = depth;
        depth += line.matches('{').count() as i32 - line.matches('}').count() as i32;
        let t = line.trim();
        if !t.contains("return") { continue; }
        if before > 1 { return false; }
        if t.starts_with("if") || t.starts_with("else") || t.starts_with("case")
            || t.starts_with("default") || t.contains('?') { return false; }
        if before == 1 {
            if t.contains(&format!("return {}", value)) { unconditional = true; } else { return false; }
        }
    }
    unconditional
}

/// Check every engfunc() call on `line` against ENGFUNC_PARAM_TYPES; returns
/// (rule_id, message) for each positional literal/type mismatch found.
fn engfunc_param_mismatches(line: &str) -> Vec<(&'static str, String)> {
    let mut out = Vec::new();
    for args in extract_call_args(line, "engfunc") {
        if args.is_empty() {
            continue;
        }
        let selector = args[0].trim();
        let Some((_, types)) = ENGFUNC_PARAM_TYPES.iter().find(|(name, _)| *name == selector) else {
            continue;
        };
        for (i, expected) in types.iter().enumerate() {
            let Some(kind) = expected else { continue };
            let Some(arg) = args.get(i + 1) else { continue };
            let arg = arg.trim();
            match kind {
                EfType::I if RE_FLOAT_LITERAL.is_match(arg) => {
                    out.push(("engfunc_int_float", format!(
                        "float literal {} into {}'s int/entity parameter #{} (warning 213); reinterpreted bit-for-bit as a huge integer - drop the decimals",
                        arg, selector, i + 1
                    )));
                }
                // int 0 is bit-identical to float 0.0 - only non-zero int literals are unsafe here
                EfType::F if RE_INT_LITERAL.is_match(arg) && arg.trim_start_matches('-') != "0" => {
                    out.push(("engfunc_float_int", format!(
                        "integer literal {} into {}'s Float parameter #{} (warning 213); reinterpreted bit-for-bit as ~1e-44 - add .0",
                        arg, selector, i + 1
                    )));
                }
                _ => {}
            }
        }
    }
    out
}

/// Positional parameter types for the handful of Ham_* forwards that mix Float and Int/entity
/// scalars AND are actually used in CS/ZP scripting (ham_const.inc documents ~470 forwards
/// total, but most are mod-specific to TFC/NS/SC/ESF/DOD/TS and irrelevant here). Verified
/// against each constant's own "Forward params:" doc comment. Index 0 = `this` (args[1] of the
/// ExecuteHam(B) call); `None` = vector/string argument, left unchecked (see ENGFUNC_PARAM_TYPES).
static HAM_PARAM_TYPES: &[(&str, &[Option<EfType>])] = &[
    ("Ham_TakeDamage", &[Some(EfType::I), Some(EfType::I), Some(EfType::I), Some(EfType::F), Some(EfType::I)]),
    ("Ham_TakeHealth", &[Some(EfType::I), Some(EfType::F), Some(EfType::I)]),
    ("Ham_TraceAttack", &[Some(EfType::I), Some(EfType::I), Some(EfType::F), None, Some(EfType::I), Some(EfType::I)]),
    ("Ham_Use", &[Some(EfType::I), Some(EfType::I), Some(EfType::I), Some(EfType::I), Some(EfType::F)]),
    ("Ham_CS_Player_Blind", &[Some(EfType::I), Some(EfType::F), Some(EfType::F), Some(EfType::F), Some(EfType::I)]),
    ("Ham_CS_Player_GetAutoaimVector", &[Some(EfType::I), Some(EfType::F), None]),
];

/// SetHamParam{Integer,Float}(which, ..) numbers "which" differently from ExecuteHam's own
/// argument list: a Float:vec[3] forward parameter is addressed as 3 CONSECUTIVE Float
/// `which` slots (one per x/y/z component), not 1 slot. Confirmed against real-world usage:
/// `SetHamParamFloat(4/5/6, direction[0/1/2] * resist)` inside a Ham_TraceAttack hook (direction
/// is TraceAttack's 4th forward param) - an earlier version of this table treated the vector as
/// a single unchecked slot and misread components 5/6 as hitting the (nonexistent) int slots
/// that follow, a false positive caught by corpus validation. Only forwards actually reachable
/// via SetHamParam need an entry here (RegisterHam pre-hooks only).
static HAM_WHICH_PARAM_TYPES: &[(&str, &[EfType])] = &[
    ("Ham_TakeDamage", &[EfType::I, EfType::I, EfType::I, EfType::F, EfType::I]),
    ("Ham_TakeHealth", &[EfType::I, EfType::F, EfType::I]),
    ("Ham_TraceAttack", &[EfType::I, EfType::I, EfType::F, EfType::F, EfType::F, EfType::F, EfType::I, EfType::I]),
    ("Ham_Use", &[EfType::I, EfType::I, EfType::I, EfType::I, EfType::F]),
    ("Ham_CS_Player_Blind", &[EfType::I, EfType::F, EfType::F, EfType::F, EfType::I]),
    ("Ham_CS_Player_GetAutoaimVector", &[EfType::I, EfType::F]),
];

fn ham_param_mismatches(line: &str) -> Vec<(&'static str, String)> {
    let mut out = Vec::new();
    for func in ["ExecuteHam", "ExecuteHamB"] {
        for args in extract_call_args(line, func) {
            if args.is_empty() {
                continue;
            }
            let selector = args[0].trim();
            let Some((_, types)) = HAM_PARAM_TYPES.iter().find(|(name, _)| *name == selector) else {
                continue;
            };
            for (i, expected) in types.iter().enumerate() {
                let Some(kind) = expected else { continue };
                let Some(arg) = args.get(i + 1) else { continue };
                let arg = arg.trim();
                match kind {
                    EfType::I if RE_FLOAT_LITERAL.is_match(arg) => {
                        out.push(("ham_int_float", format!(
                            "float literal {} into {}'s int/entity parameter #{} ({}(...)) - reinterpreted bit-for-bit as a huge integer - drop the decimals",
                            arg, selector, i + 1, func
                        )));
                    }
                    // int 0 is bit-identical to float 0.0 - only non-zero int literals are unsafe here
                    EfType::F if RE_INT_LITERAL.is_match(arg) && arg.trim_start_matches('-') != "0" => {
                        out.push(("ham_float_int", format!(
                            "integer literal {} into {}'s Float parameter #{} ({}(...)) - reinterpreted bit-for-bit as ~1e-44/1e-43 - add .0",
                            arg, selector, i + 1, func
                        )));
                    }
                    _ => {}
                }
            }
        }
    }
    out
}

/// Positional parameter types for a handful of amxmodx.inc core natives whose signature mixes
/// Float: and plain-int params (unlike engfunc/ExecuteHam these are NORMALLY tagged natives, so
/// amxxpc already emits warning 213 for a mismatch here - same "catch it before compiling"
/// posture as set_task_int_interval/pev_float_int, just extended to more natives). Index 0 is
/// the FIRST real argument (no selector to skip, unlike ENGFUNC/HAM_PARAM_TYPES).
static AMXMODX_PARAM_TYPES: &[(&str, &[Option<EfType>])] = &[
    ("set_hudmessage", &[Some(EfType::I), Some(EfType::I), Some(EfType::I), Some(EfType::F), Some(EfType::F), Some(EfType::I), Some(EfType::F), Some(EfType::F), Some(EfType::F), Some(EfType::F), Some(EfType::I), Some(EfType::I)]),
    ("set_dhudmessage", &[Some(EfType::I), Some(EfType::I), Some(EfType::I), Some(EfType::F), Some(EfType::F), Some(EfType::I), Some(EfType::F), Some(EfType::F), Some(EfType::F), Some(EfType::F)]),
    ("emit_sound", &[Some(EfType::I), Some(EfType::I), None, Some(EfType::F), Some(EfType::F), Some(EfType::I), Some(EfType::I)]),
    ("change_task", &[Some(EfType::I), Some(EfType::F), Some(EfType::I)]),
];

fn amxmodx_param_mismatches(line: &str) -> Vec<(&'static str, String)> {
    let mut out = Vec::new();
    for (name, types) in AMXMODX_PARAM_TYPES {
        for args in extract_call_args(line, name) {
            for (i, expected) in types.iter().enumerate() {
                let Some(kind) = expected else { continue };
                let Some(arg) = args.get(i) else { continue };
                let arg = arg.trim();
                match kind {
                    EfType::I if RE_FLOAT_LITERAL.is_match(arg) => {
                        out.push(("amxmodx_int_float", format!(
                            "float literal {} into {}()'s int parameter #{} (warning 213) - reinterpreted bit-for-bit as a huge integer - drop the decimals",
                            arg, name, i + 1
                        )));
                    }
                    EfType::F if RE_INT_LITERAL.is_match(arg) && arg.trim_start_matches('-') != "0" => {
                        out.push(("amxmodx_float_int", format!(
                            "integer literal {} into {}()'s Float parameter #{} (warning 213) - reinterpreted bit-for-bit as ~1e-44/1e-43 - add .0",
                            arg, name, i + 1
                        )));
                    }
                    _ => {}
                }
            }
        }
    }
    out
}

/// Engine module (engine.inc) entity_get_*/entity_set_* natives are keyed by an EV_* constant
/// whose prefix names the field's real data family (engine_const.inc). The native family
/// picked by the caller (int/float/vector/edict/string/byte) is never cross-checked by the
/// compiler against that prefix - passing an EV_FL_ (Float) field to entity_set_int(), for
/// example, silently reads/writes the wrong bit pattern.
static ENGINE_EV_PREFIX_FAMILY: &[(&str, &str)] = &[
    ("EV_INT_", "int"),
    ("EV_FL_", "float"),
    ("EV_VEC_", "vector"),
    ("EV_ENT_", "edict"),
    ("EV_SZ_", "string"),
    ("EV_BYTE_", "byte"),
];
static RE_ENTITY_GETSET: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"\bentity_(?:get|set)_(int|float|vector|edict2?|string|byte)\s*\(\s*[^,]+,\s*(EV_[A-Za-z0-9_]+)").unwrap()
});

fn entity_ev_mismatch(line: &str) -> Vec<String> {
    let mut out = Vec::new();
    for caps in RE_ENTITY_GETSET.captures_iter(line) {
        let func_family = match caps.get(1).unwrap().as_str() {
            "edict2" => "edict",
            other => other,
        };
        let constant = caps.get(2).unwrap().as_str();
        if let Some((prefix, expected)) = ENGINE_EV_PREFIX_FAMILY.iter().find(|(p, _)| constant.starts_with(p))
            && *expected != func_family {
            out.push(format!(
                "{} ({}* field) passed to entity_*_{}() - use entity_*_{}() instead, or the wrong bit pattern is read/written",
                constant, prefix, func_family, expected
            ));
        }
    }
    out
}
static RE_USERID_INDEX: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"\w+\[\s*get_user_userid\s*\(").unwrap());
static RE_FIND_ENT_CONST: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"while\s*\(\s*\(?\s*\w+\s*=\s*(?:find_ent_by_(?:class|owner|target)\s*\(\s*(?:-1|0)\s*,|engfunc\s*\(\s*EngFunc_FindEntityByString\s*,\s*(?:-1|0)\s*,)").unwrap()
});
static RE_PRECACHE_MP3: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r#"\b(precache_sound|emit_sound)\s*\([^)]*"[^"]+\.mp3""#).unwrap()
});
static RE_SOUND_PREFIX: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r#"\b(precache_sound|emit_sound)\s*\([^"]*"sound/"#).unwrap()
});
static RE_MP3_LOADING: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r#"(?i)client_cmd\s*\([^;]*"(?:mp3\s+play|spk)[^"]*loading"#).unwrap()
});
static RE_TE_RELIABLE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"\bmessage_begin\s*\(\s*MSG_(ALL|ONE)\s*,\s*SVC_TEMPENTITY").unwrap()
});
static RE_CHANGELEVEL: LazyLock<Regex> = LazyLock::new(|| Regex::new(r#"server_cmd\s*\(\s*"changelevel"#).unwrap());
static RE_DEPRECATED: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"\b(md5|md5_file|strbreak)\s*\(").unwrap());
static RE_GEOIP_CODE_OVERFLOW: LazyLock<Regex> = LazyLock::new(|| {
    // geoip_code2/3 (not the _ex variants) document a one-cell buffer overflow on unknown IPs.
    Regex::new(r"\b(geoip_code[23])\s*\(").unwrap()
});
static RE_DEPRECATED_DISCONNECT: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"\bpublic\s+client_disconnect\s*\(").unwrap()
});
static RE_RESERVED_DEFINE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"^\s*#define\s+(MAX_PLAYERS|MAX_NAME_LENGTH|MAX_STRING_LENGTH|MAX_MOTD_LENGTH|MAX_IP_LENGTH|MAX_AUTHID_LENGTH)\b").unwrap()
});
static RE_CONST_COND: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"\bif\s*\(\s*(0|1|true|false)\s*\)").unwrap());
static RE_EMPTY_STMT_HEAD: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^\s*(if|while)\s*\(").unwrap());
static RE_SELF_ASSIGN: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"^\s*([A-Za-z_][\w\[\]]*)\s*=\s*([A-Za-z_][\w\[\]]*)\s*;?\s*$").unwrap()
});
static RE_STRING_ASSIGN: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r#"^\s*([A-Za-z_]\w*)\s*=\s*"([^"]*)"\s*;?\s*$"#).unwrap()
});
static RE_ARRAY_SIZE_DECL: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"\bnew\s+(?:const\s+)?(?:\w+:)?(\w+)\s*\[\s*(\d+)\s*\]").unwrap()
});
static RE_ARR_WRITE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"\b([A-Za-z_]\w*)\[\s*(-?\d+)\s*\]\s*=").unwrap());
static RE_ARR_CMP: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"\b([A-Za-z_]\w*)\s*(==|!=)\s*([A-Za-z_]\w*)\b").unwrap());
static RE_CMP_STMT: LazyLock<Regex> = LazyLock::new(|| {
    // require the trailing `;` - without it the line is usually a multi-line condition
    Regex::new(r"^\s*[A-Za-z_][\w\[\]]*\s*==\s*[^;=|&<>]+;\s*$").unwrap()
});
static RE_STRLEN_LOOP: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"for\s*\([^;]*;[^;]*\bstrlen\s*\(").unwrap());
static RE_GET_CVAR: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"\bget_cvar_(num|float|string)\s*\(").unwrap());
static RE_NEW_ARRAY: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"\bnew\s+(?:const\s+)?(?:\w+:)?\w+\s*\[\s*(\d+)\s*\]").unwrap());
static RE_RW_FILE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"\b(read_file|write_file)\s*\(").unwrap());
static RE_PRECACHE_CALL: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"\bprecache_(model|sound|generic)\s*\(").unwrap());
static RE_DIV_RUNTIME: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"[/%]\s*(get_playersnum|get_maxplayers|get_pcvar_num|get_pcvar_float)\s*\(").unwrap()
});
// ExecuteHamB(Ham_TakeDamage|Ham_Killed, victim, inflictor, attacker, ...):
// captures inflictor (1) and attacker (2) when both are plain identifiers.
static RE_HAM_DAMAGE_ARGS: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"ExecuteHamB\s*\(\s*Ham_(?:TakeDamage|Killed)\s*,\s*[^,]+,\s*([A-Za-z_]\w*)\s*,\s*([A-Za-z_]\w*)\s*[,)]").unwrap()
});
// Identifiers that clearly name an entity, not a player slot.
static RE_ENTITY_NAME: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?i)^(ent\d*|entity|g_?boss\w*|boss\w*|shard|rocket|projectile|bolt|mine|turret|puddle|pool|wall|spit|orb|trap|ball|nade|grenade|beam|pet|minion)$").unwrap()
});
// Player-slot identifiers: never flagged as "entity used as attacker".
static RE_PLAYER_NAME: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?i)^(id|attacker|owner|killer|player|pid|idx|user|victim|target|iPlayer|plr)$").unwrap()
});
static RE_REMOVE_ENT_CURSOR: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"\b(?:fm_)?remove_entity\s*\(\s*([A-Za-z_]\w*)\s*\)|EngFunc_RemoveEntity\s*,\s*([A-Za-z_]\w*)\s*\)").unwrap()
});
static RE_ENT_ITERATOR: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?:find_ent_by_class|find_ent_in_sphere|EngFunc_FindEntityByString|EngFunc_FindEntityInSphere)").unwrap()
});
static RE_SPHERE_ITERATOR: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?:find_ent_in_sphere|EngFunc_FindEntityInSphere)").unwrap()
});
static RE_HAM_DAMAGE_CALL: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"ExecuteHamB\s*\(\s*Ham_(?:TakeDamage|Killed)\b").unwrap()
});
// "spawn" e "blocked"/"traceattack"/"keyvalue" faltavam aqui: os tres plugins que
// derrubaram o server (zp50_objective_remover, zp50_buy_zones, zp50_gameplay_fixes)
// liberavam a edict dentro de um FM_Spawn chamado "fw_Spawn", e a regra
// remove_entity_in_callback nao disparava porque o nome nao casava.
static RE_ENGINE_CALLBACK_FN: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?i)(think|touch|takedamage|killed|prethink|postthink|spawn|blocked|traceattack|keyvalue|addtofullpack)").unwrap()
});
// get_tr2 com membro float/vetor SEM o 3o parametro por referencia. O fakemeta faz
//     case TR_flFraction: ptr = MF_GetAmxAddr(amx, params[3]); *ptr = ...
// sem checar a contagem de argumentos (o set_tr2 checa, o get_tr2 nao). Chamado com
// 2 argumentos ele le params[3] fora do array e ESCREVE no endereco que sair dali.
// Derrubou o servidor de producao: SIGSEGV em fakemeta_amxx_i386.so!get_tr2+228,
// em zp50_gamemode_chaos / _protect_jeep / _boss_teddy.
static RE_TR2_BYREF_MEMBER: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"\bget_tr2\s*\(\s*[^,()]+,\s*(TR_flFraction|TR_vecEndPos|TR_vecPlaneNormal|TR_flPlaneDist)\s*\)").unwrap()
});
// A bare `set_pev(id, pev_velocity, <var>)` replaces the whole velocity vector.
// Legitimate knockback/speed-boost code combines it with the player's current
// velocity (xs_vec_add, a manual `[0]+=`, or a prior `pev(id, pev_velocity, ...)`
// read into the same var); a plain overwrite silently erases fall/jump momentum.
static RE_SET_VELOCITY: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"\bset_pev\s*\(\s*([A-Za-z_]\w*)\s*,\s*pev_velocity\s*,\s*([A-Za-z_]\w*)\s*\)").unwrap()
});
// read_argv/read_args copy raw client-supplied command text. Handing that buffer
// straight to client_cmd/engclient_cmd/server_cmd re-executes it as a console
// command line, so a player can chain `;` to inject arbitrary commands (the
// AMXX client_cmd docs call this out explicitly - never forward unsanitized
// input to it).
static RE_READ_ARGV_BUF: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"\bread_arg(?:v|s)\s*\(\s*(?:\d+\s*,\s*)?([A-Za-z_]\w*)\s*,").unwrap()
});
static RE_CMD_EXEC_VAR: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"\b(client_cmd|engclient_cmd|server_cmd)\s*\(\s*(?:[^,()]+,\s*)?([A-Za-z_]\w*)\s*\)").unwrap()
});
// zp50_class_zombie.inc/zp50_class_human.inc: native zp_class_(zombie|human)_get_max_health(id,
// classid) - PLAYER index first, class id second. A call with the class-looking identifier
// first is the classic reversed-argument bug.
static RE_ZP_MAXHEALTH: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?i)\b(zp_class_(?:zombie|human)_get_max_health)\s*\(\s*(\w*class\w*)\s*,\s*(\w+)\s*\)").unwrap()
});
// zp50_class_zombie.inc/zp50_class_human.inc/zp50_items.inc doc comments: "Use this on the
// class/item select pre forward" - menu_text_add natives only affect the menu entry AMXX is
// currently building, which only exists while the matching select_pre forward is executing.
static RE_ZP_MENU_TEXT_ADD: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"\b(zp_class_zombie_menu_text_add|zp_class_human_menu_text_add|zp_items_menu_text_add)\s*\(").unwrap()
});
static RE_PRAGMA_DYNAMIC: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"#pragma\s+dynamic").unwrap());
static RE_GLOBAL_NEW: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^new\s+(.+)$").unwrap());
static RE_DECL_NAME: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(?:^|,)\s*(?:const\s+)?(?:\w+:)?([A-Za-z_]\w*)").unwrap());
static RE_LOCAL_NEW: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"\bnew\s+(?:const\s+)?(?:\w+:)?([A-Za-z_]\w*)").unwrap());
static RE_PLAYER_ARR_32: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"\bnew\s+(?:const\s+)?(?:\w+:)?([A-Za-z_]\w*)\s*\[\s*32\s*\]").unwrap()
});
static RE_LOOP_HEADER: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"\b(for|while)\s*\(").unwrap());
static RE_CONTAIN_COND: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"\b(?:if|while)\s*\(\s*!?\s*(contain|containi)\s*\(").unwrap()
});
static RE_STRCMP_COND: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"\b(?:if|while)\s*\(\s*strcmp\s*\(").unwrap());
static RE_SQL_FIELDNUM_COND: LazyLock<Regex> = LazyLock::new(|| {
    // sqlx.inc: SQL_FieldNameToNum returns -1 on failure, but column 0 is a valid, falsy result.
    Regex::new(r"\b(?:if|while)\s*\(\s*!?\s*SQL_FieldNameToNum\s*\(").unwrap()
});
static RE_FUNCID_COND: LazyLock<Regex> = LazyLock::new(|| {
    // amxmodx.inc: get_func_id/get_xvar_id return -1 on failure, but id 0 is a valid, falsy result.
    Regex::new(r"\b(?:if|while)\s*\(\s*!?\s*(?:get_func_id|get_xvar_id)\s*\(").unwrap()
});
static RE_FUNCID_ASSIGN: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"\b([A-Za-z_]\w*)\s*=\s*(?:get_func_id|get_xvar_id)\s*\(").unwrap()
});
// zp50_items_const.inc/zp50_class_zombie_const.inc/zp50_class_human_const.inc/
// zp50_gamemodes_const.inc: ZP_INVALID_ITEM/ZP_INVALID_ZOMBIE_CLASS/ZP_INVALID_HUMAN_CLASS/
// ZP_INVALID_GAME_MODE are all `-1` (truthy in Pawn), while id 0 is a valid, falsy result -
// same inverted-truthiness trap as get_func_id/get_xvar_id above.
static RE_ZP_ID_COND: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"\b(?:if|while)\s*\(\s*!?\s*zp_(?:items|class_zombie|class_human|gamemodes)_get_id\s*\(").unwrap()
});
static RE_ZP_ID_ASSIGN: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"\b([A-Za-z_]\w*)\s*=\s*zp_(?:items|class_zombie|class_human|gamemodes)_get_id\s*\(").unwrap()
});
static RE_CMP_OP: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"[=!<>]=|[<>]").unwrap());
static RE_ZP_REG_STMT: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"^\s*zp_(items|class_zombie|class_human|gamemodes)_register\s*\(").unwrap()
});
static RE_ZP_GET_INIT: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"\bzp_(?:items|class_zombie|class_human|gamemodes)_get_(?:id|count)\s*\(").unwrap()
});
static RE_ZP_FW_INFECT: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"public\s+zp_fw_core_(?:infect|cure)(?:_post)?\s*\(\s*\w+\s*,\s*(\w+)\s*\)").unwrap()
});
static RE_ZP_SELECT_PRE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"public\s+zp_fw_(?:items|class_zombie|class_human)_select_pre\s*\(\s*\w+\s*,\s*(\w+)").unwrap()
});
static RE_ZP_CORE_PRE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"public\s+zp_fw_core_(?:infect|cure)_pre\s*\(").unwrap()
});
static RE_ZP43_NATIVE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"\bzp_(get_user_zombie|register_extra_item|register_zombie_class|get_user_ammo_packs|set_user_ammo_packs)\s*\(").unwrap()
});
static RE_DEATHMSG_REG: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r#"register_event\s*\(\s*"DeathMsg"\s*,\s*"(\w+)""#).unwrap()
});
static RE_READ_DATA1: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"new\s+(\w+)\s*=\s*read_data\s*\(\s*1\s*\)").unwrap());
static RE_PRECACHE_MODEL_LIT: LazyLock<Regex> = LazyLock::new(|| Regex::new(r#"precache_model\s*\(\s*"([^"]+)""#).unwrap());
static RE_SET_MODEL_LIT: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r#"(?:entity_set_model\s*\(\s*[^,]+,\s*|EngFunc_SetModel\s*,\s*[^,]+,\s*|set_pev\s*\(\s*[^,]+,\s*pev_model\s*,\s*)"([^"]+)""#).unwrap()
});
static RE_CREATE_ENT_ANY: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"\bcreate_entity\s*\(|EngFunc_CreateNamedEntity").unwrap()
});
static RE_REMOVE_ENT_ANY: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"remove_entity\s*\(|REMOVE_ENTITY|EngFunc_RemoveEntity|FL_KILLME").unwrap()
});
static RE_FWD_ZERO_ARG: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"public\s+(plugin_init|plugin_cfg|plugin_precache|plugin_end|plugin_natives)\s*\(\s*([^)\s][^)]*)\)").unwrap()
});
static RE_FWD_ONE_ARG: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"public\s+(client_putinserver|client_command|client_infochanged)\s*\(([^)]*)\)").unwrap()
});
static RE_CASE_LABEL: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^\s*case\s+[^:]+:\s*(//.*)?$").unwrap());
static RE_PP_DIRECTIVE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^\s*#(if|ifdef|ifndef|else|elseif|emit|endif)\b").unwrap());
static RE_CALLBACK_STR: LazyLock<Regex> = LazyLock::new(|| {
    // first arg (no comma/paren inside), then the quoted callback name
    Regex::new(r#"\b(register_clcmd|register_concmd|register_srvcmd|register_logevent|register_message|menu_create)\s*\([^,()]+,\s*"([A-Za-z_]\w*)""#).unwrap()
});
/// Callback registrations whose handler must be a `public` function. Each
/// regex captures the native in group 1 and the callback name in group 2.
/// These are the families the original `registered_callback_public` regex
/// missed; `RegisterHam` has the callback as its **third** argument, hence the
/// separate shape.
pub(crate) static RE_CALLBACK_MORE: LazyLock<Vec<Regex>> = LazyLock::new(|| {
    vec![
        Regex::new(r#"\b(register_event)\s*\(\s*"[^"]*"\s*,\s*"([A-Za-z_]\w*)""#).unwrap(),
        Regex::new(r#"\b(register_forward)\s*\(\s*[^,()]+(?:\([^)]*\))?\s*,\s*"([A-Za-z_]\w*)""#).unwrap(),
        Regex::new(r#"\b(RegisterHam(?:FromEntity|Player)?)\s*\(\s*[^,]+,\s*"[^"]*"\s*,\s*"([A-Za-z_]\w*)""#).unwrap(),
        Regex::new(r#"\b(register_think)\s*\(\s*"[^"]*"\s*,\s*"([A-Za-z_]\w*)""#).unwrap(),
        Regex::new(r#"\b(register_touch)\s*\(\s*"[^"]*"\s*,\s*"[^"]*"\s*,\s*"([A-Za-z_]\w*)""#).unwrap(),
        Regex::new(r#"\b(register_impulse)\s*\(\s*[^,]+,\s*"([A-Za-z_]\w*)""#).unwrap(),
        Regex::new(r#"\b(register_logevent)\s*\(\s*"[^"]*"\s*,\s*[^,]+,\s*"([A-Za-z_]\w*)""#).unwrap(),
    ]
});

static RE_MENU_CREATE_HANDLER: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r#"\bmenu_create\s*\(\s*"[^"]*"\s*,\s*"([A-Za-z_]\w*)""#).unwrap()
});
static RE_INCLUDE_LINE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r#"^\s*#include\s*[<"]([^>"]+)[>"]"#).unwrap());
static RE_PRAGMA_NAME: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"^\s*#pragma\s+([A-Za-z_]\w*)").unwrap());
// SQL injection: a `%s` in a query string (directly or via format()) without
// SQL_QuoteString/SQL_QuoteStringFmt.
static RE_SQL_PREPARE_LITERAL: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r#"SQL_PrepareQuery\s*\([^,]+,\s*"[^"]*%s[^"]*""#).unwrap()
});
static RE_FORMAT_SQL: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r#"\bformat(?:_ex)?\s*\(\s*([A-Za-z_]\w*)\s*,[^;]*"[^"]*%s[^"]*""#).unwrap()
});
static RE_GET_PLAYERS_FLAGS: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r#"get_players\s*\(\s*[^,]+,\s*[^,]+,\s*"([a-i]+)""#).unwrap()
});
static RE_FIND_PLAYER_FLAGS: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r#"find_player\s*\(\s*"([a-m]+)""#).unwrap()
});
static RE_REGISTER_EVENT_CB: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r#"register_event\s*\(\s*"([A-Za-z_]\w*)"\s*,\s*"([A-Za-z_]\w*)"#).unwrap()
});
static RE_READ_DATA_INDEX: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"\bread_data\s*\(\s*(\d+)\s*\)").unwrap());

/// Event argument counts for the handful of events whose layout is stable and
/// documented. Unknown/custom events are deliberately absent, so the rule never
/// guesses.
static EVENT_ARGS: &[(&str, usize)] = &[
    ("DeathMsg", 3),
    ("Damage", 3),
    ("CurWeapon", 3),
    ("StatusValue", 2),
    ("StatusIcon", 2),
    ("TeamInfo", 2),
    ("SayText", 4),
    ("TextMsg", 3),
];
static RE_SIZEOF_NAME: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"\bsizeof\s*\(?\s*([A-Za-z_]\w*)").unwrap());

/// The pragmas `amxxpc` accepts (sc2.c). Anything else is warning 207 and is
/// silently ignored, which is how a typo (`#pragma tabize 4`) loses its effect.
static KNOWN_PRAGMAS: &[&str] = &[
    "align", "amxlimit", "codepage", "compress", "ctrlchar", "defclasslib", "deprecated",
    "dynamic", "expclass", "explib", "library", "loadlib", "pack", "rational", "reqlib",
    "reqclass", "semicolon", "showstackusageinfo", "tabsize", "unused",
];

static RE_PUBLIC_HANDLED: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"return\s+PLUGIN_HANDLED\b").unwrap());
static RE_IDENT_ONLY: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^[A-Za-z_]\w*$").unwrap());
static RE_HAM_DMG_CB: LazyLock<Regex> = LazyLock::new(|| {
    // Ham_TakeDamage only: the bullet/pellet path is the confirmed crash. Ham_Touch is
    // excluded on purpose - self-removing pickups in Touch are the ubiquitous safe idiom.
    Regex::new(r#"RegisterHam\s*\(\s*Ham_(TakeDamage)\s*,\s*"[^"]*"\s*,\s*"(\w+)""#).unwrap()
});
static RE_SYNC_REMOVE_ENT: LazyLock<Regex> = LazyLock::new(|| {
    // Immediate edict free. FL_KILLME is the SAFE deferred pattern - intentionally excluded.
    Regex::new(r"\bremove_entity\s*\(|\bEngFunc_RemoveEntity\b|\bREMOVE_ENTITY\s*\(").unwrap()
});
static RE_REGISTERHAM_ANY: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r#"RegisterHam\s*\(\s*(Ham_\w+)\s*,\s*"[^"]*"\s*,\s*"(\w+)""#).unwrap()
});
static RE_SET_HAM_PARAM: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"\bSetHamParam(Integer|Float)\s*\(\s*(\d+)\s*,").unwrap()
});
// `flag = true` in a squashed body - one half of a hand-rolled re-entry guard.
static RE_BOOL_FLAG_SET: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"\b(\w+)=true\b").unwrap());
// ExecuteHamB re-fires every registered hook of that Ham_ function (ExecuteHam does not).
static RE_EXECUTE_HAM_B: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"\bExecuteHamB\s*\(\s*(Ham_\w+)").unwrap()
});
// register_message(<msgid expr>, "callback") - the id expression is kept verbatim so the
// handler's own message_begin can be compared against it.
static RE_REGISTER_MESSAGE_ID: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r#"\bregister_message\s*\(\s*([^,()]+(?:\([^()]*\))?[^,]*?)\s*,\s*"(\w+)"\s*\)"#).unwrap()
});
// message_begin(dest, <msgid expr>, ...) - `emessage_begin` is the safe form and is excluded.
static RE_MESSAGE_BEGIN_ID: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?:^|[^e_\w])message_begin\s*\(\s*[^,]+,\s*([^,)]+)").unwrap()
});
/// Constructor → destructor pairs documented in the bundled includes. Every
/// row is a native whose own doc comment says the returned handle must be freed
/// (`cellarray.inc`, `celltrie.inc`, `datapack.inc`, `sqlx.inc`, `nvault.inc`,
/// `regex.inc`, `sockets.inc`, `textparse_*.inc`, `json.inc`,
/// `fakemeta.inc`, `hamsandwich.inc`, `amxmodx.inc`).
pub const HANDLE_FAMILIES: &[(&str, &str)] = &[
    ("ArrayCreate", "ArrayDestroy"),
    ("ArrayClone", "ArrayDestroy"),
    ("TrieCreate", "TrieDestroy"),
    ("TrieSnapshotCreate", "TrieSnapshotDestroy"),
    ("TrieIterCreate", "TrieIterDestroy"),
    ("CreateDataPack", "DestroyDataPack"),
    ("CreateStack", "DestroyStack"),
    ("CreateHamItemInfo", "FreeHamItemInfo"),
    ("CreateMultiForward", "DestroyForward"),
    ("CreateOneForward", "DestroyForward"),
    ("create_tr2", "free_tr2"),
    ("create_kvd", "free_kvd"),
    ("SQL_MakeDbTuple", "SQL_FreeHandle"),
    ("SQL_MakeStdTuple", "SQL_FreeHandle"),
    ("SQL_Connect", "SQL_FreeHandle"),
    ("nvault_open", "nvault_close"),
    ("regex_compile", "regex_free"),
    ("regex_compile_ex", "regex_free"),
    ("socket_open", "socket_close"),
    ("SMC_CreateParser", "SMC_DestroyParser"),
    ("INI_CreateParser", "INI_DestroyParser"),
    ("json_parse", "json_free"),
    ("dbi_connect", "dbi_close"),
    ("dbi_query", "dbi_free_result"),
    // `fopen_close` owns the "never closed" case; the pair is here so the
    // path-aware `resource_leak_on_return` can see it too.
    ("fopen", "fclose"),
];

/// The destructor paired with a constructor, if it is one zplint knows.
fn handle_destructor(create: &str) -> Option<&'static str> {
    HANDLE_FAMILIES.iter().find(|(c, _)| *c == create).map(|(_, d)| *d)
}

/// True when `ident` is filled from player-controlled input in this function.
fn is_user_controlled(body_sq: &str, ident: &str) -> bool {
    body_sq.contains(&format!("read_args({},", ident))
        || body_sq.contains(&format!("read_argv(1,{},", ident))
        || captured_ident(&RE_GET_USER_NAME_ARG, body_sq, ident)
        || captured_ident(&RE_GET_USER_AUTHID_ARG, body_sq, ident)
}

static RE_CVAR_PTR_ASSIGN: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"^\s*(?:new\s+(?:const\s+)?)?(?:[A-Za-z_]\w*:)?([A-Za-z_]\w*)\s*=\s*get_cvar_pointer\s*\(").unwrap()
});
static RE_GET_USER_NAME_ARG: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"\bget_user_name\([^,]+,([A-Za-z_]\w*)").unwrap());
static RE_GET_USER_AUTHID_ARG: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"\bget_user_authid\([^,]+,([A-Za-z_]\w*)").unwrap());
static RE_READ_ARGV_ARG: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"\bread_argv\([^,]+,([A-Za-z_]\w*)").unwrap());

fn captured_ident(re: &Regex, hay: &str, ident: &str) -> bool {
    re.captures_iter(hay)
        .any(|c| c.get(1).is_some_and(|m| m.as_str() == ident))
}

static PATH_TRAVERSAL_SINKS: &[(&str, usize)] = &[
    ("fopen", 0),
    ("read_file", 0),
    ("write_file", 0),
    ("delete_file", 0),
    ("file_exists", 0),
    ("dir_exists", 0),
    ("rmdir", 0),
    ("mkdir", 0),
    ("unlink", 0),
    ("file_size", 0),
    ("rename_file", 0),
    ("rename_file", 1),
];

/// Detect nested `/*` inside an active `/* ... */` block comment on the raw source
/// (before `strip_block_comments` strips it). Respects `//` (including `//*`),
/// string literals, and `#pragma ctrlchar '\'`.
pub(crate) fn detect_nested_comments(
    raw: &str,
    config: &RulesConfig,
    issues: &mut Vec<crate::rules::LintIssue>,
) {
    if !config.enabled("nested_comment") {
        return;
    }
    let esc = if raw.contains(r"#pragma ctrlchar '\'") { '\\' } else { '^' };
    let mut chars = raw.chars().peekable();
    let mut lineno = 1usize;
    let mut in_block = false;
    let mut reported_in_block = false;
    let mut in_line = false;
    let mut in_str = false;
    let mut in_char = false;

    while let Some(c) = chars.next() {
        if c == '\n' {
            lineno += 1;
            in_line = false;
            in_str = false;
            in_char = false;
            continue;
        }
        if in_block {
            if c == '*' && chars.peek() == Some(&'/') {
                chars.next();
                in_block = false;
                reported_in_block = false;
            } else if c == '/' && chars.peek() == Some(&'*') {
                chars.next();
                if !reported_in_block {
                    issues.push(iss(
                        lineno,
                        "nested '/*' inside a block comment (warning 216) - block comments do not nest cleanly in Pawn; close the outer comment first".into(),
                        "nested_comment",
                        false,
                    ));
                    reported_in_block = true;
                }
            }
            continue;
        }
        if in_line {
            continue;
        }
        if in_str {
            if c == esc && chars.peek() != Some(&'\n') {
                chars.next();
            } else if c == '"' {
                in_str = false;
            }
            continue;
        }
        if in_char {
            if c == esc && chars.peek() != Some(&'\n') {
                chars.next();
            } else if c == '\'' {
                in_char = false;
            }
            continue;
        }
        match c {
            '"' => in_str = true,
            '\'' => in_char = true,
            '/' if chars.peek() == Some(&'/') => {
                chars.next();
                in_line = true;
            }
            '/' if chars.peek() == Some(&'*') => {
                chars.next();
                in_block = true;
                reported_in_block = false;
            }
            _ => {}
        }
    }
}

/// Count parameters in the definition of `handler` (top-level only, definition
/// header across lines if needed). Returns `None` if no non-prototype definition
/// of `handler` exists in `lines`.
fn handler_def_param_count(lines: &[&str], sanitized: &[(String, bool)], handler: &str) -> Option<(usize, usize)> {
    static RE_HANDLER_DEF: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(r"^\s*(?:(?:public|stock|static)\s+)*(?:[A-Za-z_]\w*:)?([A-Za-z_]\w*)\s*\(").unwrap()
    });
    for (idx, (san, _)) in sanitized.iter().enumerate() {
        let Some(caps) = RE_HANDLER_DEF.captures(san) else { continue };
        if !caps.get(1).is_some_and(|m| m.as_str() == handler) { continue; }
        let m = caps.get(0).unwrap();
        // Combine lines until the matching `)` closes at depth 0
        let mut combined = String::new();
        let mut started = false;
        let mut depth = 0i32;
        let mut after_paren = String::new();
        let mut finished = false;
        for (offset_line, (s, _)) in sanitized.iter().enumerate().skip(idx) {
            let slice = if offset_line == idx { &s[m.end() - 1..] } else { s.as_str() };
            for (ci, ch) in slice.char_indices() {
                if !started {
                    if ch == '(' {
                        started = true;
                        depth = 1;
                    }
                    continue;
                }
                match ch {
                    '(' => {
                        depth += 1;
                        combined.push(ch);
                    }
                    ')' => {
                        depth -= 1;
                        if depth == 0 {
                            after_paren = slice[ci + 1..].to_string();
                            finished = true;
                            break;
                        }
                        combined.push(ch);
                    }
                    _ => combined.push(ch),
                }
            }
            if finished {
                break;
            }
            combined.push(' ');
        }
        if !finished {
            continue;
        }
        let trimmed_after = after_paren.trim();
        // Skip forward declarations (`forward foo(...);`) or expressions
        if trimmed_after.starts_with(';') {
            continue;
        }
        let next_nonempty = trimmed_after.chars().next().or_else(|| {
            lines
                .get(idx + 1..)
                .and_then(|rest| rest.iter().find_map(|l| l.trim().chars().next()))
        });
        if trimmed_after.is_empty() || next_nonempty == Some('{') || trimmed_after.starts_with('{') {
            let params_trimmed = combined.trim();
            let count = if params_trimmed.is_empty() {
                0
            } else {
                split_top_level(params_trimmed, ',').len()
            };
            return Some((idx + 1, count));
        }
    }
    None
}

fn is_user_controlled_for_path(body_sq: &str, ident: &str) -> bool {
    is_user_controlled(body_sq, ident) || captured_ident(&RE_READ_ARGV_ARG, body_sq, ident)
}

fn has_path_traversal_check(body: &str, body_sq: &str) -> bool {
    body_sq.contains("replace")
        || body_sq.contains("contain")
        || body_sq.contains("strfind")
        || body_sq.contains("isalnum")
        || body_sq.contains("isalpha")
        || body_sq.contains("isdigit")
        || body.contains("\"..\"")
        || body.contains("'/'")
        || body.contains("'\\'")
        || body.contains("'^\\'")
        || body.contains("'\\\\'")
}

/// `if (!h) return` / `if (h == 0) return` is the correct early exit after a
/// failed allocation, not a leak path.
fn guarded_invalid_return(line: &str, prev: &str, var: &str) -> bool {
    let s = squash(line);
    let p = squash(prev);
    s.contains(&format!("if(!{})", var))
        || s.contains(&format!("if({}==0)", var))
        || s.contains(&format!("if({}<1)", var))
        || s.contains(&format!("{}==Empty_Handle", var))
        || s.contains(&format!("{}==INVALID_HANDLE", var))
        || p.contains(&format!("if(!{})", var))
        || p.contains(&format!("if({}==0)", var))
        || p.contains(&format!("if({}<1)", var))
        || p.contains(&format!("{}==Empty_Handle", var))
        || p.contains(&format!("{}==INVALID_HANDLE", var))
}

// Dynamic handles that the plugin owns and must free (cellarray/celltrie/datapack docs:
// "plugins are responsible for freeing all handles they acquire").
static RE_HANDLE_NEW: LazyLock<Regex> = LazyLock::new(|| {
    let names = HANDLE_FAMILIES.iter().map(|(c, _)| *c).collect::<Vec<_>>().join("|");
    Regex::new(&format!(
        r"\bnew\s+(?:\w+:)?([A-Za-z_]\w*)\s*=\s*({names})\s*\("
    ))
    .unwrap()
});

// Destructors, plus the two that predate the table. Used by
// `handle_use_after_destroy`; `SQL_FreeHandle` and friends take the handle
// directly, while ArrayDestroy/TrieDestroy/free_tr2 take it by reference.
static RE_HANDLE_DESTROY: LazyLock<Regex> = LazyLock::new(|| {
    let mut names: Vec<&str> = HANDLE_FAMILIES.iter().map(|(_, d)| *d).collect();
    names.extend(["menu_destroy", "fclose"]);
    names.sort_unstable();
    names.dedup();
    Regex::new(&format!(
        r"\b({})\s*\(\s*([A-Za-z_]\w*)\s*\)",
        names.join("|")
    ))
    .unwrap()
});
// random_num()'s upper bound is INCLUSIVE, so a bare sizeof/ArraySize overruns by one.
static RE_RANDOM_NUM_BOUND: LazyLock<Regex> = LazyLock::new(|| {
    // The bound must be the WHOLE second argument - `sizeof x - 1` is the correct form and
    // must not match, so the alternatives are closed and immediately followed by random_num's `)`.
    Regex::new(r"\brandom_num\s*\(\s*[^,]+,\s*(sizeof\s*\(\s*[A-Za-z_]\w*\s*\)|sizeof\s+[A-Za-z_]\w*|ArraySize\s*\(\s*[A-Za-z_]\w*\s*\))\s*\)").unwrap()
});
// A whole function definition line: optional storage class, optional return tag, name,
// parameter list, and nothing but an opening brace after it. Keyword-led lines (`if (...)`,
// `while (...)`) are excluded by the caller.
static RE_DECL_KEYWORD: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"^\s*(?:public|stock|static|native|forward)\b").unwrap()
});
static RE_FUNC_HEADER: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"^\s*(?:(?:public|stock|static|forward)\s+)*(?:[A-Za-z_]\w*:)?([A-Za-z_]\w*)\s*\([^;()]*\)\s*\{?\s*$").unwrap()
});
static RE_STMT_KEYWORD: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"^\s*(?:if|while|for|switch|return|case|default|else|do|new|native)\b").unwrap()
});
// Message arguments are 1-based: amxmodx/messages.cpp guards every accessor with
// `if (index < 1 || index > m_CurParam)` and raises "Invalid message argument %d".
static RE_MSG_ARG_INDEX: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"\b((?:get|set)_msg_arg_\w+)\s*\(\s*(-?\d+)\s*[,)]").unwrap()
});
// Network field widths of the HL message protocol - a wider literal is silently truncated
// on the wire (write_byte(300) arrives as 44).
static RE_WRITE_LITERAL: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"\b(?:e?write_(byte|char|short))\s*\(\s*(-?\d+)\s*\)").unwrap()
});
// set_task(<time>, "<callback>", <taskid>) - the task id is what the callback receives.
static RE_SET_TASK_CB: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r#"\bset_task(?:_ex)?\s*\(\s*[^,]+,\s*"(\w+)"\s*,\s*([A-Za-z_]\w*)"#).unwrap()
});
static RE_ENTITY_FIELD_ACCESS: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"\b(?:set_pev|pev|entity_get_\w+|entity_set_\w+|ExecuteHamB?)\s*\(").unwrap()
});
static RE_ENTITY_VALIDITY_GUARD: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"\b(?:pev_valid|is_valid_ent|valid_ent|is_nullent)\s*\(").unwrap()
});
static RE_SAY_CLCMD: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r#"\bregister_clcmd\s*\(\s*"say(?:_team)?"\s*,\s*"(\w+)""#).unwrap()
});
static RE_CS_SET_MODEL: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"\bcs_set_user_model\s*\(").unwrap());
// Handle-freeing natives: after these the variable is dead (ArrayDestroy/TrieDestroy even
// zero it by reference "to aid in preventing accidental usage after destroy").
// The pattern itself is built from `HANDLE_FAMILIES` above.
// A repeating task ("b" flag) keyed by a player index must be cancelled when that player
// leaves, or it keeps firing on an empty slot.
static RE_TASK_ID_PLAYER: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?i)\b(id|player|victim|attacker|index|iPlayer|plr|user|client)\b").unwrap()
});
static RE_ALLOC_STRING: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"\bEngFunc_AllocString\b").unwrap()
});
// Per-frame / per-touch engine callbacks: anything allocating from the map hunk here is fatal.
static RE_PER_FRAME_FN: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?i)(prethink|postthink|playermove|_think|think$|touch|emitsound|startframe|addtofullpack)").unwrap()
});

/// Strip string/char literal contents and `//` comments. `esc` is the file's
/// escape character: AMXX defaults to `^`, overridable via `#pragma ctrlchar`.
/// Returns the sanitized line and whether a double-quoted string was left open.
pub(crate) fn sanitize_line(line: &str, esc: char) -> (String, bool) {
    let mut out = String::with_capacity(line.len());
    let mut chars = line.chars().peekable();
    let mut in_str = false;
    let mut in_char = false;
    while let Some(c) = chars.next() {
        if in_str {
            if c == esc {
                chars.next();
                continue;
            }
            if c == '"' {
                in_str = false;
                out.push('"');
            }
            continue;
        }
        if in_char {
            if c == esc {
                chars.next();
                continue;
            }
            if c == '\'' {
                in_char = false;
                out.push('\'');
            }
            continue;
        }
        match c {
            '"' => { in_str = true; out.push('"'); }
            '\'' => { in_char = true; out.push('\''); }
            '/' if chars.peek() == Some(&'/') => break,
            _ => out.push(c),
        }
    }
    (out, in_str)
}

/// True if the byte offset `pos` in `line` is outside any string literal.
fn outside_string(line: &str, pos: usize, esc: char) -> bool {
    let mut in_str = false;
    let mut skip = false;
    for (i, c) in line.char_indices() {
        if i >= pos { break; }
        if skip { skip = false; continue; }
        if in_str && c == esc { skip = true; continue; }
        if c == '"' { in_str = !in_str; }
    }
    !in_str
}

/// True when the balanced `(...)` condition starting after the opening paren is
/// immediately followed by only `;` (an empty statement).
fn condition_ends_with_semicolon(after_paren: &str) -> bool {
    let mut depth = 1i32;
    for (i, c) in after_paren.char_indices() {
        match c {
            '(' => depth += 1,
            ')' => {
                depth -= 1;
                if depth == 0 {
                    return after_paren[i + 1..].trim() == ";";
                }
            }
            _ => {}
        }
    }
    false
}

// Compiled once: this runs for every if/while line, and building the regex cost far more than matching.
static RE_IF_WHILE_OPEN: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"\b(if|while)\s*\(").unwrap());

/// Single `=` (not ==/!=/<=/>=/compound) at paren depth 1 of an if/while condition.
/// Depth >= 2 (the `if ((x = y))` idiom and call arguments) is not flagged.
fn assignment_in_condition(line: &str) -> bool {
    let Some(m) = RE_IF_WHILE_OPEN.find(line) else { return false; };
    let cond = &line[m.end()..];
    let mut depth = 1i32;
    let bytes: Vec<char> = cond.chars().collect();
    let mut i = 0usize;
    while i < bytes.len() {
        let c = bytes[i];
        match c {
            '(' => depth += 1,
            ')' => { depth -= 1; if depth == 0 { break; } }
            '=' if depth == 1 => {
                let prev = if i > 0 { bytes[i - 1] } else { ' ' };
                let next = if i + 1 < bytes.len() { bytes[i + 1] } else { ' ' };
                if next != '=' && !"=!<>+-*/%&|^".contains(prev) {
                    return true;
                }
            }
            _ => {}
        }
        i += 1;
    }
    false
}

/// Names declared as scalars (`new x`, `new Float:y`, `static z`). Used by
/// `sizeof_scalar`: `sizeof` on one of these is always 1 (amxxpc warning 223),
/// which is usually a sizeof/size confusion rather than intent.
fn collect_scalars(sanitized: &[(String, bool)]) -> HashSet<String> {
    let mut out = HashSet::new();
    for (san, _) in sanitized {
        let s = san.trim_start();
        let rest = if let Some(r) = s.strip_prefix("new ") {
            r
        } else if let Some(r) = s.strip_prefix("static ") {
            r
        } else if let Some(r) = s.strip_prefix("const ") {
            r
        } else {
            continue;
        };
        let mut rest = rest.trim_start();
        // Optional tag (`Float:x`, `bool:x`, `CsTeams:x`).
        if let Some(colon) = rest.find(':') {
            let tag = &rest[..colon];
            if !tag.is_empty() && tag.chars().all(|c| c.is_alphanumeric() || c == '_') {
                rest = rest[colon + 1..].trim_start();
            }
        }
        for part in split_top_level(rest, ',') {
            let part = part.trim_start();
            let name: String = part
                .chars()
                .take_while(|c| c.is_alphanumeric() || *c == '_')
                .collect();
            if name.is_empty() {
                continue;
            }
            // A declarator with `[` before its initialiser is an array.
            let lhs = part.split('=').next().unwrap_or(part);
            if !lhs.contains('[') {
                out.insert(name);
            }
        }
    }
    out
}

/// Split on `sep` only at bracket depth 0, stopping at the statement's `;`.
fn split_top_level(s: &str, sep: char) -> Vec<&str> {
    let mut out = Vec::new();
    let mut depth = 0i32;
    let mut start = 0usize;
    for (i, c) in s.char_indices() {
        match c {
            '{' | '(' | '[' => depth += 1,
            '}' | ')' | ']' => depth -= 1,
            ';' if depth == 0 => break,
            c if c == sep && depth == 0 => {
                out.push(&s[start..i]);
                start = i + c.len_utf8();
            }
            _ => {}
        }
    }
    out.push(&s[start..]);
    out
}

/// Matches `SQL_(?:PrepareQuery|ThreadQuery)\([^;]*\b{dest}\b` without compiling a regex.
fn has_sql_sink(body: &str, dest: &str) -> bool {
    for needle in ["SQL_PrepareQuery(", "SQL_ThreadQuery("] {
        let mut from = 0;
        while let Some(rel) = body[from..].find(needle) {
            let start = from + rel + needle.len();
            let stmt_end = body[start..].find(';').map_or(body.len(), |p| start + p);
            if contains_ident(&body[start..stmt_end], dest) {
                return true;
            }
            from = start;
        }
    }
    false
}

/// Matches `=[^=;\n]*\b{var}\b` without compiling a regex.
fn is_assigned_out(body_sq: &str, var: &str) -> bool {
    let bytes = body_sq.as_bytes();
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'=' && bytes.get(i + 1) != Some(&b'=') {
            let start = i + 1;
            let end = body_sq[start..].find(['=', ';', '\n']).map_or(body_sq.len(), |p| start + p);
            if contains_ident(&body_sq[start..end], var) {
                return true;
            }
            i = end;
        } else {
            i += 1;
        }
    }
    false
}

/// Matches `[(,]\s*{var}\s*[,)]` without compiling a regex.
fn has_handle_arg_use(line: &str, var: &str) -> bool {
    let mut from = 0;
    while let Some(rel) = line[from..].find(var) {
        let start = from + rel;
        let end = start + var.len();
        let prev = line[..start].trim_end().as_bytes().last().copied();
        let next = line[end..].trim_start().as_bytes().first().copied();
        if matches!(prev, Some(b'(' | b',')) && matches!(next, Some(b',' | b')')) {
            return true;
        }
        from = end;
    }
    false
}

/// Matches `\b{var}\s*=[^=]` without compiling a regex.
fn has_handle_reassign(line: &str, var: &str) -> bool {
    let is_word = |c: char| c.is_alphanumeric() || c == '_';
    let mut from = 0;
    while let Some(rel) = line[from..].find(var) {
        let start = from + rel;
        let end = start + var.len();
        let before = line[..start].chars().next_back();
        if !before.is_some_and(is_word) {
            let after = line[end..].trim_start();
            if let Some(rest) = after.strip_prefix('=') && !rest.starts_with('=') {
                return true;
            }
        }
        from = end;
    }
    false
}

/// Matches `\b{name}\[\s*(?:id|player)\s*\]` without compiling a regex.
fn has_player_index_use(hay: &str, name: &str) -> bool {
    let is_word = |c: char| c.is_alphanumeric() || c == '_';
    let mut from = 0;
    while let Some(rel) = hay[from..].find(name) {
        let start = from + rel;
        let end = start + name.len();
        let before = hay[..start].chars().next_back();
        if !before.is_some_and(is_word)
            && let Some(after_bracket) = hay[end..].strip_prefix('[')
            && let Some(close) = after_bracket.find(']')
        {
            let idx = after_bracket[..close].trim();
            if idx == "id" || idx == "player" {
                return true;
            }
        }
        from = end;
    }
    false
}

/// Matches `\bpublic\s+{cb}\s*\(` without compiling a regex.
fn is_public_def_line(line: &str, cb: &str) -> bool {
    let is_word = |c: char| c.is_alphanumeric() || c == '_';
    let mut from = 0;
    while let Some(rel) = line[from..].find("public") {
        let start = from + rel;
        let end = start + "public".len();
        let before = line[..start].chars().next_back();
        if !before.is_some_and(is_word) {
            let rest = &line[end..];
            if rest.starts_with(char::is_whitespace)
                && let Some(after_cb) = rest.trim_start().strip_prefix(cb)
                && after_cb.trim_start().starts_with('(')
            {
                return true;
            }
        }
        from = end;
    }
    false
}

static RE_PCVAR_DEREF: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"\b(?:(?:get|set|bind)_pcvar_\w+|hook_cvar_change)\s*\(\s*([A-Za-z_]\w*)\b").unwrap()
});

pub fn run(raw_clean: &str, raw_nc: &str, lines: &[&str], config: &RulesConfig, issues: &mut Vec<crate::rules::LintIssue>) {
    let esc = if raw_clean.contains(r"#pragma ctrlchar '\'") { '\\' } else { '^' };
    let sanitized: Vec<(String, bool)> = lines.iter().map(|l| sanitize_line(l, esc)).collect();
    // Same lines with `//` comments removed but string literals kept (computed once in engine.rs).
    let raw_lines: Vec<&str> = raw_nc.lines().collect();

    // Shared context: brace depth per line, loop membership, function names.
    let mut depth_before: Vec<i32> = Vec::with_capacity(lines.len());
    let mut in_loop: Vec<bool> = Vec::with_capacity(lines.len());
    {
        let mut depth = 0i32;
        let mut loop_stack: Vec<i32> = Vec::new();
        let mut pending_loop = false;
        for (san, _) in &sanitized {
            depth_before.push(depth);
            while let Some(&top) = loop_stack.last() {
                if depth < top { loop_stack.pop(); } else { break; }
            }
            in_loop.push(!loop_stack.is_empty());
            let opens = san.matches('{').count() as i32;
            let closes = san.matches('}').count() as i32;
            let is_loop_header = RE_LOOP_HEADER.is_match(san);
            if is_loop_header && opens > 0 {
                loop_stack.push(depth + 1);
            } else if is_loop_header {
                pending_loop = true;
            } else if pending_loop {
                if opens > 0 { loop_stack.push(depth + 1); }
                pending_loop = false;
            }
            depth += opens - closes;
        }
    }

    let param_lists = LazyCell::new(|| enclosing_param_lists(lines, esc));
    let publics = find_publics(raw_clean);
    let mut function_names: Vec<String> = publics.iter().map(|n| n.to_string()).collect();
    function_names.extend(find_nonpublics(raw_clean, &publics));
    let scalars = collect_scalars(&sanitized);

    let has_pragma_dynamic = RE_PRAGMA_DYNAMIC.is_match(raw_clean);
    let raw_sq = squash(raw_clean);

    // Declared array sizes (any scope) for string_assign.
    let mut array_sizes: std::collections::HashMap<String, usize> = std::collections::HashMap::new();
    // Same name declared with two different sizes in different scopes of the same file (e.g.
    // a local `parm[1]` in one function and an unrelated local `parm[2]` in another) makes the
    // single first-match-wins size below unsafe for OOB bound-checking, even though it's an
    // acceptable approximation for string_assign (which only misses a too-permissive size, not
    // a wrong one). array_index_oob uses this stricter map instead and skips ambiguous names.
    let mut array_sizes_unambiguous: std::collections::HashMap<String, usize> = std::collections::HashMap::new();
    let mut array_sizes_ambiguous: HashSet<String> = HashSet::new();
    for (san, _) in &sanitized {
        for caps in RE_ARRAY_SIZE_DECL.captures_iter(san) {
            if let Ok(n) = caps.get(2).unwrap().as_str().parse::<usize>() {
                let name = caps.get(1).unwrap().as_str().to_string();
                array_sizes.entry(name.clone()).or_insert(n);
                match array_sizes_unambiguous.get(&name) {
                    Some(&existing) if existing != n => { array_sizes_unambiguous.remove(&name); array_sizes_ambiguous.insert(name); }
                    None if !array_sizes_ambiguous.contains(&name) => { array_sizes_unambiguous.insert(name, n); }
                    _ => {}
                }
            }
        }
    }

    // Globals (depth 0 `new` declarations) for shadowing / player_array_32.
    let mut globals: HashSet<String> = HashSet::new();
    let mut player32: Vec<(usize, String)> = Vec::new();
    for (i, (san, _)) in sanitized.iter().enumerate() {
        if depth_before[i] != 0 { continue; }
        if let Some(caps) = RE_GLOBAL_NEW.captures(san.trim_start()) {
            let decls = caps.get(1).unwrap().as_str();
            let stop = decls.find(&['=', '['][..]).unwrap_or(decls.len());
            for c in RE_DECL_NAME.captures_iter(&decls[..stop.min(decls.len())]) {
                globals.insert(c.get(1).unwrap().as_str().to_string());
            }
            // multi declarations after `[..]` are rare; also record simple names conservatively
            for c in RE_PLAYER_ARR_32.captures_iter(san) {
                player32.push((i + 1, c.get(1).unwrap().as_str().to_string()));
            }
        }
    }

    for (i, line) in lines.iter().enumerate() {
        let lineno = i + 1;
        let stripped = line.trim();
        if stripped.is_empty() || stripped.starts_with("//") || stripped.starts_with('*') { continue; }
        let (san, unterminated) = &sanitized[i];
        let san_trim = san.trim();

        // --- compile-structure ---
        if config.enabled("else_paren") && RE_ELSE_PAREN.is_match(san) && !san.contains("else if") {
            issues.push(iss(lineno, "'else (cond)' derails the parser (error 029/010) - use 'else if (cond)'".into(), "else_paren", false));
        }

        if config.enabled("unterminated_string") && *unterminated
            && !line.trim_end().ends_with('\\') && !line.trim_end().ends_with('^') {
            // a continuation of a multi-line string starts mid-string on this line
            let prev_continues = lines[..i].iter().rev().find(|l| !l.trim().is_empty())
                .map(|l| l.trim_end().ends_with('\\') || l.trim_end().ends_with('^'))
                .unwrap_or(false);
            if !prev_continues {
                issues.push(iss(lineno, "unterminated string literal (error 037: possibly non-terminated string)".into(), "unterminated_string", false));
            }
        }

        if config.enabled("line_too_long") && line.len() > 511 {
            issues.push(iss(lineno, format!("line is {} chars; amxxpc 1.8.x errors past 511 (error 075: input line too long) - split the statement", line.len()), "line_too_long", false));
        }

        if config.enabled("empty_statement") && let Some(m) = RE_EMPTY_STMT_HEAD.find(san)
            && condition_ends_with_semicolon(&san[m.end()..]) {
            // `while (...);` right after `}` is a do-while terminator
            let prev = lines[..i].iter().rev().find(|l| !l.trim().is_empty()).map(|l| l.trim()).unwrap_or("");
            if !(san_trim.starts_with("while") && (prev == "}" || prev.ends_with('}'))) {
                issues.push(iss(lineno, "semicolon right after the condition detaches the block below (error 036: empty statement)".into(), "empty_statement", false));
            }
        }

        if config.enabled("stacked_case") && RE_CASE_LABEL.is_match(san)
            && let Some(next) = lines[i + 1..].iter().find(|l| !l.trim().is_empty())
                && next.trim_start().starts_with("case ") {
                issues.push(iss(lineno, "Pawn switch has no fallthrough; stacked 'case A:' 'case B:' does not compile - use 'case A, B:'".into(), "stacked_case", false));
            }

        // --- correctness ---
        if config.enabled("string_literal_compare")
            && let Some(m) = RE_STR_COMPARE.find(line)
            && outside_string(line, m.start(), esc) && !san_trim.starts_with('#') {
            issues.push(iss(lineno, "strings cannot be compared with ==/!= (error 033) - use equal()/equali()".into(), "string_literal_compare", false));
        }

        if config.enabled("assignment_in_condition") && assignment_in_condition(san) {
            issues.push(iss(lineno, "assignment inside condition (warning 211) - use == or wrap in double parentheses if intended".into(), "assignment_in_condition", false));
        }

        if config.enabled("comparison_as_statement") && RE_CMP_STMT.is_match(san)
            && !san_trim.starts_with("for") && !san_trim.starts_with("if") && !san_trim.starts_with("while") {
            issues.push(iss(lineno, "comparison used as a statement does nothing (warning 215) - did you mean '='?".into(), "comparison_as_statement", false));
        }

        if config.enabled("self_assignment") && let Some(caps) = RE_SELF_ASSIGN.captures(san)
            && squash(caps.get(1).unwrap().as_str()) == squash(caps.get(2).unwrap().as_str()) {
            issues.push(iss(lineno, "variable assigned to itself (warning 226) - probably a typo in the source variable".into(), "self_assignment", false));
        }

        // assigning a literal that fits is legal Pawn; only a too-long literal is error 047
        if config.enabled("string_assign") && let Some(caps) = RE_STRING_ASSIGN.captures(line)
            && !["new ", "static ", "const ", "stock ", "#"].iter().any(|kw| san_trim.starts_with(kw)) {
            let name = caps.get(1).unwrap().as_str();
            let lit = caps.get(2).unwrap().as_str();
            // effective cells: escape sequences (^x) collapse to one cell, plus terminator
            let mut cells = 1usize;
            let mut esc_next = false;
            for c in lit.chars() {
                if esc_next { esc_next = false; continue; }
                if c == esc { esc_next = true; }
                cells += 1;
            }
            if let Some(size) = array_sizes.get(name)
                && cells > *size {
                issues.push(iss(lineno, format!("string of {} cells assigned to {}[{}] does not fit (error 047: array sizes do not match) - use copy()", cells, name, size), "string_assign", false));
            }
        }

        // Restricted to WRITES (`name[N] =`) on non-declaration lines: a multi-var `new a[4],
        // b[32]` statement has no leading `new` before `b[32]`, so a bare access-style regex
        // misreads every later array's own size declaration as an out-of-bounds access on
        // itself (e.g. `new name[32], authid[32]` -> "authid[32]" looks like an access to
        // array_sizes["authid"]=32). Requiring a trailing `=` and excluding declaration/
        // signature lines confines this to the real bug: an assignment through a literal
        // out-of-bounds index.
        if config.enabled("array_index_oob")
            && !["new ", "static ", "const ", "stock ", "#"].iter().any(|kw| san_trim.starts_with(kw)) {
            for caps in RE_ARR_WRITE.captures_iter(san) {
                let m = caps.get(0).unwrap();
                if san.as_bytes().get(m.end()).copied() == Some(b'=') { continue; } // `==`, not assignment
                let name = caps.get(1).unwrap().as_str();
                let Some(&size) = array_sizes_unambiguous.get(name) else { continue };
                let Ok(idx) = caps.get(2).unwrap().as_str().parse::<i64>() else { continue };
                if idx < 0 || idx as u64 >= size as u64 {
                    issues.push(iss(lineno, format!(
                        "literal index {} is out of bounds for {}[{}] (valid range 0-{}) - amxxpc rejects constant out-of-bounds indices at compile time",
                        idx, name, size, size.saturating_sub(1)
                    ), "array_index_oob", false));
                }
            }
        }

        if config.enabled("array_compare_by_ref") && !san_trim.starts_with('#') {
            for caps in RE_ARR_CMP.captures_iter(san) {
                let a = caps.get(1).unwrap();
                let op = caps.get(2).unwrap().as_str();
                let b = caps.get(3).unwrap();
                if san[b.end()..].starts_with('[') { continue; }
                let (aname, bname) = (a.as_str(), b.as_str());
                if aname != bname && array_sizes.contains_key(aname) && array_sizes.contains_key(bname) {
                    issues.push(iss(lineno, format!(
                        "'{} {} {}' compares two arrays by reference, not by content; Pawn has no array ==/!= - compare element-by-element or use equal()/equali() for strings",
                        aname, op, bname
                    ), "array_compare_by_ref", false));
                }
            }
        }

        if config.enabled("constant_condition") && RE_CONST_COND.is_match(san) {
            issues.push(iss(lineno, "constant condition dead-codes this branch (warnings 205/206) - debugging leftover?".into(), "constant_condition", false));
        }

        if config.enabled("contain_truthy") && let Some(m) = RE_CONTAIN_COND.find(san) {
            let rest = &san[m.end()..];
            let close = rest.find(')').map(|p| &rest[p..]).unwrap_or("");
            if !RE_CMP_OP.is_match(close) {
                issues.push(iss(lineno, "contain()/containi() return -1 when NOT found; bare truthiness inverts the logic - compare with != -1".into(), "contain_truthy", false));
            }
        }

        if config.enabled("strcmp_truthy") && let Some(m) = RE_STRCMP_COND.find(san) {
            let rest = &san[m.end()..];
            let close = rest.find(')').map(|p| &rest[p..]).unwrap_or("");
            if !RE_CMP_OP.is_match(close) && !san.contains("!strcmp") {
                issues.push(iss(lineno, "strcmp() returns 0 on match; bare 'if (strcmp(..))' means strings DIFFER - use equal() or '== 0'".into(), "strcmp_truthy", false));
            }
        }

        if config.enabled("sql_fieldname_truthy") && let Some(m) = RE_SQL_FIELDNUM_COND.find(san) {
            let rest = &san[m.end()..];
            let close = rest.find(')').map(|p| &rest[p..]).unwrap_or("");
            if !RE_CMP_OP.is_match(close) {
                issues.push(iss(lineno, "SQL_FieldNameToNum() returns -1 when the column doesn't exist, but column 0 is a valid (falsy) result; bare 'if (SQL_FieldNameToNum(..))' misreads column 0 as failure - compare with != -1".into(), "sql_fieldname_truthy", false));
            }
        }

        if config.enabled("func_id_truthy") && let Some(m) = RE_FUNCID_COND.find(san) {
            let rest = &san[m.end()..];
            let close = rest.find(')').map(|p| &rest[p..]).unwrap_or("");
            if !RE_CMP_OP.is_match(close) {
                issues.push(iss(lineno, "get_func_id()/get_xvar_id() return -1 on failure, but id 0 is a valid (falsy) result; bare 'if (get_func_id(..))' misreads id 0 as failure - compare with != -1".into(), "func_id_truthy", false));
            }
        }

        // the more common real-world idiom assigns the id to a variable first, then tests it
        // bare a line or two later (e.g. `new x = get_xvar_id(name); if (x) ...`)
        if config.enabled("func_id_truthy") && let Some(caps) = RE_FUNCID_ASSIGN.captures(san) {
            let var = caps.get(1).unwrap().as_str();
            let body_sq = squash(&enclosing_body(lines, i));
            if body_sq.contains(&format!("if({})", var)) || body_sq.contains(&format!("if(!{})", var))
                || body_sq.contains(&format!("while({})", var)) || body_sq.contains(&format!("while(!{})", var)) {
                issues.push(iss(lineno, format!("'{}' holds a get_func_id()/get_xvar_id() result (-1 on failure, but id 0 is valid); a bare 'if ({})' in this function misreads id 0 as failure - compare with != -1", var, var), "func_id_truthy", false));
            }
        }

        if config.enabled("zp_id_get_truthy") && let Some(m) = RE_ZP_ID_COND.find(san) {
            let rest = &san[m.end()..];
            let close = rest.find(')').map(|p| &rest[p..]).unwrap_or("");
            if !RE_CMP_OP.is_match(close) {
                issues.push(iss(lineno, "zp_*_get_id() returns ZP_INVALID_* (-1) on failure, but id 0 is a valid (falsy) result; bare 'if (zp_*_get_id(..))' misreads id 0 as failure - compare with != -1 (or the matching ZP_INVALID_* constant)".into(), "zp_id_get_truthy", false));
            }
        }

        if config.enabled("zp_id_get_truthy") && let Some(caps) = RE_ZP_ID_ASSIGN.captures(san) {
            let var = caps.get(1).unwrap().as_str();
            let body_sq = squash(&enclosing_body(lines, i));
            if body_sq.contains(&format!("if({})", var)) || body_sq.contains(&format!("if(!{})", var))
                || body_sq.contains(&format!("while({})", var)) || body_sq.contains(&format!("while(!{})", var)) {
                issues.push(iss(lineno, format!("'{}' holds a zp_*_get_id() result (ZP_INVALID_* is -1 on failure, but id 0 is valid); a bare 'if ({})' in this function misreads id 0 as failure - compare with != -1 (or the matching ZP_INVALID_* constant)", var, var), "zp_id_get_truthy", false));
            }
        }

        if config.enabled("formatex_self") {
            for args in extract_call_args(line, "formatex") {
                if args.len() >= 3 && RE_IDENT_ONLY.is_match(args[0].trim()) {
                    let buf = args[0].trim();
                    if args.iter().skip(2).any(|a| crate::rules::contains_ident(a, buf)) {
                        issues.push(iss(lineno, format!("formatex() output buffer \"{}\" is also an input; formatex skips copy-back checking - use format()", buf), "formatex_self", false));
                    }
                }
            }
        }

        // --- tag mismatch ---
        if config.enabled("set_task_int_interval") && let Some(caps) = RE_TASK_INT.captures(san)
            && caps.get(1).unwrap().as_str() != "0" {
            issues.push(iss(lineno, format!("set_task interval {} is an integer (warning 213); the bit pattern becomes ~1e-44s (runs every frame) - write {}.0", caps.get(1).unwrap().as_str(), caps.get(1).unwrap().as_str()), "set_task_int_interval", false));
        }

        if config.enabled("pev_float_int") && RE_PEV_FLOAT_INT.is_match(san) {
            issues.push(iss(lineno, "integer literal into a Float pev field (warning 213); e.g. pev_health 100 becomes ~1.4e-43 (instant death) - add .0".into(), "pev_float_int", false));
        }

        if config.enabled("int_native_float") && RE_INT_NATIVE_FLOAT.is_match(san) {
            issues.push(iss(lineno, "float literal into an integer native (warning 213); 100.0 becomes 1120403456 - drop the decimals or use floatround()".into(), "int_native_float", false));
        }

        if config.enabled("cs_float_int") && RE_CS_INT_FLOAT.is_match(san) {
            issues.push(iss(lineno, "integer literal into a cstrike.inc Float parameter (warning 213); e.g. cs_set_c4_explode_time(id, 10) becomes ~1.4e-44 - add .0".into(), "cs_float_int", false));
        }

        if config.enabled("fun_float_int") && RE_FUN_INT_FLOAT.is_match(san) {
            issues.push(iss(lineno, "integer literal into set_user_maxspeed/set_user_gravity's Float parameter (warning 213); e.g. set_user_gravity(id, 1) becomes ~1.4e-45 - add .0".into(), "fun_float_int", false));
        }

        for (rule_id, msg) in engfunc_param_mismatches(san) {
            if config.enabled(rule_id) {
                issues.push(iss(lineno, msg, rule_id, false));
            }
        }

        if config.enabled("entity_ev_type_mismatch") {
            for msg in entity_ev_mismatch(san) {
                issues.push(iss(lineno, msg, "entity_ev_type_mismatch", false));
            }
        }

        for (rule_id, msg) in ham_param_mismatches(san) {
            if config.enabled(rule_id) {
                issues.push(iss(lineno, msg, rule_id, false));
            }
        }

        for (rule_id, msg) in amxmodx_param_mismatches(san) {
            if config.enabled(rule_id) {
                issues.push(iss(lineno, msg, rule_id, false));
            }
        }

        // --- runtime crashes ---
        if config.enabled("userid_as_index") && RE_USERID_INDEX.is_match(san) {
            issues.push(iss(lineno, "get_user_userid() is a session counter (can be 500+), not a client index - indexing an array with it is run time error 4".into(), "userid_as_index", false));
        }

        if config.enabled("find_ent_no_advance") && RE_FIND_ENT_CONST.is_match(san) {
            issues.push(iss(lineno, "entity-search loop restarts from a constant every iteration - infinite loop, server freezes; pass the previous entity as start index".into(), "find_ent_no_advance", false));
        }

        if config.enabled("div_by_runtime") && let Some(m) = RE_DIV_RUNTIME.find(san)
            && outside_string(line, m.start(), esc) {
            issues.push(iss(lineno, "division/modulo by a runtime value that can be zero (empty server / cvar 0) - run time error 11; guard > 0 first".into(), "div_by_runtime", false));
        }

        if config.enabled("pragma_dynamic_stack") && !has_pragma_dynamic
            && (line.starts_with(' ') || line.starts_with('\t'))
            && let Some(caps) = RE_NEW_ARRAY.captures(san)
            && caps.get(1).unwrap().as_str().parse::<u32>().unwrap_or(0) >= 2048 {
            issues.push(iss(lineno, format!("local array of {} cells can blow the default 4096-cell AMX stack (run time error 3) - add #pragma dynamic or make it global/static", caps.get(1).unwrap().as_str()), "pragma_dynamic_stack", false));
        }

        // --- engine/HLDS ---
        if config.enabled("precache_mp3") && RE_PRECACHE_MP3.is_match(line) {
            issues.push(iss(lineno, ".mp3 cannot go through precache_sound/emit_sound - use precache_generic(\"sound/...\") + client_cmd \"mp3 play\"".into(), "precache_mp3", false));
        }

        if config.enabled("sound_prefix") && RE_SOUND_PREFIX.is_match(line) {
            issues.push(iss(lineno, "precache_sound/emit_sound paths are relative to sound/ - \"sound/x.wav\" resolves to sound/sound/x.wav and never plays".into(), "sound_prefix", false));
        }

        if config.enabled("mp3_loading_path") && RE_MP3_LOADING.is_match(line) {
            issues.push(iss(lineno, "GoldSrc clients reject stufftext containing 'loading' - this mp3/spk path is silently blocked (amxmodx issue #818)".into(), "mp3_loading_path", false));
        }

        if config.enabled("te_reliable") && RE_TE_RELIABLE.is_match(san) {
            issues.push(iss(lineno, "SVC_TEMPENTITY on the reliable channel (MSG_ALL/MSG_ONE) can overflow netchan and kick players - use MSG_BROADCAST/MSG_ONE_UNRELIABLE".into(), "te_reliable", false));
        }

        if config.enabled("changelevel_cmd") && RE_CHANGELEVEL.is_match(line) {
            issues.push(iss(lineno, "server_cmd(\"changelevel\") skips the server_changelevel forward and map validity check - use is_map_valid() + change_level()".into(), "changelevel_cmd", false));
        }

        if config.enabled("hud_channel_range") {
            for args in extract_call_args(san, "set_hudmessage") {
                if let Some(ch) = args.get(10).and_then(|a| a.trim().parse::<i32>().ok())
                    && !(-1..=4).contains(&ch) {
                    issues.push(iss(lineno, format!("set_hudmessage channel {} - clients only have channels 1-4 (or -1 auto); other values are masked by the engine and stomp channels unpredictably", ch), "hud_channel_range", false));
                }
            }
        }

        if config.enabled("geoip_code_overflow") && let Some(caps) = RE_GEOIP_CODE_OVERFLOW.captures(san) {
            let name = caps.get(1).unwrap().as_str();
            issues.push(iss(lineno, format!("{}() overflows its result buffer by one cell on an unknown IP - use {}_ex() instead", name, name), "geoip_code_overflow", false));
        }

        // --- deprecated / defines ---
        if config.enabled("deprecated_symbols") {
            if let Some(caps) = RE_DEPRECATED.captures(san) {
                issues.push(iss(lineno, format!("{}() is deprecated in AMXX 1.9 (warning 233) - use the hasher API / argbreak()", caps.get(1).unwrap().as_str()), "deprecated_symbols", false));
            }
            if RE_DEPRECATED_DISCONNECT.is_match(san) {
                issues.push(iss(lineno, "client_disconnect is deprecated in AMXX 1.9 - client_disconnected also fires for aborted connections (prevents state leaks)".into(), "deprecated_symbols", false));
            }
        }

        if config.enabled("define_reserved_const") && let Some(caps) = RE_RESERVED_DEFINE.captures(line) {
            issues.push(iss(lineno, format!("#define {} redefines an amxconst.inc constant (warning 201); a different value silently desynchronizes buffer sizes", caps.get(1).unwrap().as_str()), "define_reserved_const", false));
        }

        // --- perf (loop / hot path) ---
        if config.enabled("strlen_in_loop") && RE_STRLEN_LOOP.is_match(san) {
            issues.push(iss(lineno, "strlen() in the loop condition is recomputed every iteration (O(n^2)) - cache the length before the loop".into(), "strlen_in_loop", false));
        }

        if in_loop[i] {
            if config.enabled("buffer_in_loop") && let Some(caps) = RE_NEW_ARRAY.captures(san)
                && caps.get(1).unwrap().as_str().parse::<u32>().unwrap_or(0) >= 64 {
                issues.push(iss(lineno, "array declared inside a loop body is re-zeroed every iteration - hoist it out of the loop".into(), "buffer_in_loop", false));
            }
            if config.enabled("read_file_loop") && RE_RW_FILE.is_match(san) {
                issues.push(iss(lineno, "read_file/write_file reopen and rescan the file per call (O(n^2) in loops) - use fopen/fgets/fputs/fclose".into(), "read_file_loop", false));
            }
            if config.enabled("precache_in_loop") && RE_PRECACHE_CALL.is_match(san) {
                issues.push(iss(lineno, "precache_* inside a loop risks the 512-entry engine precache limit (fatal Host_Error at map start)".into(), "precache_in_loop", false));
            }
            // The engine iterators (find_ent_by_class, FindEntityByString, ...) use the
            // handle itself as the cursor for the next search. Freeing it inside the loop
            // hands a dead edict back to the engine on the next turn -> crash in the game
            // DLL. FL_KILLME defers the removal to the end of the frame.
            if config.enabled("remove_in_ent_loop") && let Some(caps) = RE_REMOVE_ENT_CURSOR.captures(san) {
                let var = caps.get(1).or_else(|| caps.get(2)).map(|m| m.as_str()).unwrap_or("");
                let header = lines[i.saturating_sub(20)..i].iter().rev()
                    .find(|l| RE_ENT_ITERATOR.is_match(l) && l.contains('='));
                if !var.is_empty() && header.is_some_and(|h| h.contains(var)) {
                    issues.push(iss(lineno, format!("remove_entity({}) frees the cursor of the enclosing entity iterator - the next turn hands a dead edict back to the engine (game DLL crash); mark FL_KILLME instead", var), "remove_in_ent_loop", false));
                }
            }
            // Killing a player inside a sphere iteration can end the round, which makes
            // other plugins delete entities - the iterator then walks freed memory.
            // Only the innermost enclosing loop counts: after the "collect first, apply
            // after" rewrite the damage sits in a plain for() below the sphere while(),
            // and that shape is exactly the fix - it must not be flagged.
            if config.enabled("damage_in_sphere_loop") && RE_HAM_DAMAGE_CALL.is_match(san)
                && lines[i.saturating_sub(30)..i].iter().rev()
                    .find(|l| RE_LOOP_HEADER.is_match(l))
                    .is_some_and(|l| RE_SPHERE_ITERATOR.is_match(l) && l.contains('=')) {
                issues.push(iss(lineno, "damage applied inside a FindEntityInSphere iteration - a lethal hit can end the round and delete entities, leaving the engine cursor on freed memory; collect the targets first, apply damage after the loop".into(), "damage_in_sphere_loop", false));
            }
        }

        // The game DLL casts `attacker` to CBasePlayer on the death path. Passing an
        // entity index there makes it read player fields out of non-player memory
        // (segfault inside cs.so). The entity belongs in the inflictor slot.
        if config.enabled("ham_attacker_entity") && let Some(caps) = RE_HAM_DAMAGE_ARGS.captures(san) {
            let inflictor = caps.get(1).unwrap().as_str();
            let attacker = caps.get(2).unwrap().as_str();
            let looks_like_entity = RE_ENTITY_NAME.is_match(attacker)
                || (attacker == inflictor && !RE_PLAYER_NAME.is_match(attacker));
            if looks_like_entity && !RE_PLAYER_NAME.is_match(attacker) {
                issues.push(iss(lineno, format!("'{}' is an entity but is passed as the attacker of Ham_TakeDamage/Ham_Killed - the game DLL casts the attacker to CBasePlayer and reads player fields out of non-player memory (crash in cs.so); pass the owning player or 0 (world) and keep the entity as inflictor", attacker), "ham_attacker_entity", false));
            }
        }

        // Removing an entity from inside its own engine callback frees an edict the
        // engine still dereferences after the callback returns.
        if config.enabled("remove_entity_in_callback") && RE_REMOVE_ENT_CURSOR.is_match(san)
            && let Some(f) = enclosing_function_name(lines, i, &function_names)
            && RE_ENGINE_CALLBACK_FN.is_match(&f) {
            issues.push(iss(lineno, format!("remove_entity inside the engine callback '{}' frees an edict the engine still dereferences after the callback returns - mark FL_KILLME and let the engine remove it at the end of the frame", f), "remove_entity_in_callback", false));
        }

        // Float/vector TraceResult members REQUIRE the byref 3rd argument.
        if config.enabled("tr2_missing_byref") && let Some(caps) = RE_TR2_BYREF_MEMBER.captures(san) {
            let member = caps.get(1).map(|m| m.as_str()).unwrap_or("");
            issues.push(iss(lineno, format!("get_tr2(..., {}) called without the byref 3rd argument - fakemeta reads params[3] unconditionally (unlike set_tr2, which validates the count), so it takes garbage past the parameter array as an AMX address and writes to it (segfault in get_tr2); pass a Float: variable: new Float:v; get_tr2(h, {}, v)", member, member), "tr2_missing_byref", true));
        }

        // Custom knockback/speed abilities that overwrite pev_velocity outright wipe
        // whatever fall/jump momentum the player already had (production incident:
        // characters would stick to the ground or lose bhop chains mid-air).
        if config.enabled("velocity_overwrite_no_add") && let Some(caps) = RE_SET_VELOCITY.captures(san) {
            let id = caps.get(1).unwrap().as_str();
            let var = caps.get(2).unwrap().as_str();
            let body_sq = squash(&enclosing_body(lines, i)).replace("set_pev(", "");
            let combines_existing = body_sq.contains(&format!("pev({},pev_velocity,{}", id, var))
                || body_sq.contains(&format!("pev({},pev_velocity", id)) && (
                    body_sq.contains(&format!("{}[0]+=", var)) || body_sq.contains(&format!("{}[1]+=", var))
                    || body_sq.contains(&format!("{}[2]+=", var)) || body_sq.contains("xs_vec_add")
                    || body_sq.contains(&format!("vector_add({}", var))
                );
            if !combines_existing {
                issues.push(iss(lineno, format!("set_pev({}, pev_velocity, {}) overwrites the whole velocity vector instead of adding to it - this silently erases fall damage/jump momentum; read the current pev_velocity into {} first and add the boost, or use velocity_by_aim/xs_vec_add", id, var, var), "velocity_overwrite_no_add", false));
            }
        }

        // zp_class_zombie_get_max_health(id, classid) - reversed args (classid, id) compile
        // fine (both are cell/int) but read the wrong table row silently.
        if config.enabled("zp_maxhealth_arg_order") && let Some(caps) = RE_ZP_MAXHEALTH.captures(san) {
            let native = caps.get(1).unwrap().as_str();
            let first = caps.get(2).unwrap().as_str();
            let second = caps.get(3).unwrap().as_str();
            if !second.to_lowercase().contains("class") {
                issues.push(iss(lineno, format!("{}({}, {}) - the native is (id, classid), player index first; \"{}\" looks like the class id and is in the first slot", native, first, second, first), "zp_maxhealth_arg_order", false));
            }
        }

        // Client command text handed straight to client_cmd/engclient_cmd/server_cmd
        // lets a player inject arbitrary console commands via `;` (AMXX docs: never
        // forward unsanitized input to these natives).
        if config.enabled("cmd_injection_read_argv") && let Some(caps) = RE_CMD_EXEC_VAR.captures(san) {
            let cmd_fn = caps.get(1).unwrap().as_str();
            let var = caps.get(2).unwrap().as_str();
            let body_sq = squash(&enclosing_body(lines, i));
            let fed_by_read_argv = RE_READ_ARGV_BUF.captures_iter(&body_sq)
                .any(|c| c.get(1).unwrap().as_str() == var);
            if fed_by_read_argv {
                issues.push(iss(lineno, format!("{}(..., {}) forwards a read_argv/read_args buffer straight to a command native - a player can chain \";\" to inject arbitrary console commands; validate/allowlist the value or build the call with format() instead of passing the raw client text", cmd_fn, var), "cmd_injection_read_argv", false));
            }
        }

        if config.enabled("get_cvar_hotpath") && let Some(m) = RE_GET_CVAR.find(san)
            && outside_string(line, m.start(), esc) {
            let f = enclosing_function_name(lines, i, &function_names);
            if !matches!(f.as_deref(), Some("plugin_init") | Some("plugin_cfg") | Some("plugin_precache") | Some("plugin_natives") | Some("plugin_end") | None) {
                issues.push(iss(lineno, "get_cvar_* does a string lookup per call - cache the pointer from register_cvar() and use get_pcvar_* (docs: 'dozens of times faster')".into(), "get_cvar_hotpath", false));
            }
        }

        // --- format injection ---
        if config.enabled("format_injection") {
            let candidates: [(&str, usize); 3] = [("client_print", 3), ("console_print", 2), ("log_amx", 1)];
            for (native, fmt_count) in candidates {
                for args in extract_call_args(san, native) {
                    if args.len() == fmt_count && RE_IDENT_ONLY.is_match(args[fmt_count - 1].trim()) {
                        let ident = args[fmt_count - 1].trim().to_string();
                        let body_sq = squash(&enclosing_body(lines, i));
                        let user_controlled = body_sq.contains(&format!("read_args({},", ident))
                            || (body_sq.contains("read_argv(") && body_sq.contains(&format!(",{},", ident)))
                            || body_sq.contains(&format!("get_user_name({},", ident).replacen(ident.as_str(), "", 1))
                            || captured_ident(&RE_GET_USER_NAME_ARG, &body_sq, &ident);
                        if user_controlled {
                            issues.push(iss(lineno, format!("{}() format argument \"{}\" holds user text; a '%' in chat/nickname is interpreted as a format specifier - use a literal \"%s\"", native, ident), "format_injection", false));
                        }
                    }
                }
            }
        }

        // --- SQL injection ---
        if config.enabled("sql_injection") {
            let raw_line = raw_lines.get(i).copied().unwrap_or(line);
            let body_sq = squash(&enclosing_body(lines, i));
            if RE_SQL_PREPARE_LITERAL.is_match(raw_line) {
                let user_arg = extract_call_args(san, "SQL_PrepareQuery")
                    .first()
                    .is_some_and(|args| {
                        args.iter().skip(2).any(|a| {
                            let a = a.trim();
                            RE_IDENT_ONLY.is_match(a) && is_user_controlled(&body_sq, a)
                        })
                    });
                if user_arg {
                    issues.push(iss(
                        lineno,
                        "SQL_PrepareQuery() format string contains %s and a user-controlled argument - a quote breaks out of the SQL literal; quote it with SQL_QuoteString/SQL_QuoteStringFmt (SQL injection)".into(),
                        "sql_injection",
                        false,
                    ));
                }
            } else if let Some(caps) = RE_FORMAT_SQL.captures(raw_line) {
                let dest = caps.get(1).unwrap().as_str();
                let body = &body_sq;
                let sink = has_sql_sink(body, dest);
                let user_arg = extract_call_args(san, "format")
                    .first()
                    .is_some_and(|args| {
                        args.iter().skip(2).any(|a| {
                            let a = a.trim();
                            RE_IDENT_ONLY.is_match(a) && is_user_controlled(body, a)
                        })
                    });
                if sink && !body.contains("SQL_QuoteString") && user_arg {
                    let lineno_sql = lines
                        .iter()
                        .enumerate()
                        .skip(i)
                        .find(|(_, l)| {
                            let s = squash(l);
                            (s.contains("SQL_PrepareQuery(") || s.contains("SQL_ThreadQuery("))
                                && s.contains(dest)
                        })
                        .map(|(j, _)| j + 1)
                        .unwrap_or(lineno);
                    issues.push(iss(
                        lineno_sql,
                        "SQL query built with format()'s %s without SQL_QuoteString - user text can break out of the SQL literal (SQL injection); use SQL_QuoteString/SQL_QuoteStringFmt or a whitelist".to_string(),
                        "sql_injection",
                        false,
                    ));
                }
            }
        }

        // --- get_players / find_player flag contracts ---
        if config.enabled("get_players_flags")
            && let Some(caps) = RE_GET_PLAYERS_FLAGS.captures(raw_lines.get(i).copied().unwrap_or(line))
        {
            let flags = caps.get(1).unwrap().as_str();
            if flags.contains('a') && flags.contains('b') {
                issues.push(iss(lineno, "get_players flags 'a' (exclude dead) and 'b' (exclude alive) together - no client can match, the list is always empty".into(), "get_players_flags", false));
            }
            if flags.contains('c') && flags.contains('d') {
                issues.push(iss(lineno, "get_players flags 'c' (exclude bots) and 'd' (exclude humans) together - no client can match, the list is always empty".into(), "get_players_flags", false));
            }
            if (flags.contains('e') || flags.contains('f'))
                && extract_call_args(san, "get_players")
                    .first()
                    .is_some_and(|a| a.len() < 4)
            {
                issues.push(iss(lineno, "get_players 'e'/'f' match against the team/name argument, but no fourth argument was passed".into(), "get_players_flags", false));
            }
        }
        if config.enabled("find_player_flags")
            && let Some(caps) = RE_FIND_PLAYER_FLAGS.captures(raw_lines.get(i).copied().unwrap_or(line))
        {
            let flags = caps.get(1).unwrap().as_str();
            if flags.contains('k') && (flags.contains('a') || flags.contains('b') || flags.contains('c')) {
                issues.push(iss(lineno, "find_player matches by userid ('k') and by name/authid ('a'/'b'/'c') at once - amxmodx.inc says this may not return a correct result".into(), "find_player_flags", false));
            }
            if flags.contains('f') && flags.contains('g') {
                issues.push(iss(lineno, "find_player flags 'f' (exclude dead) and 'g' (exclude alive) together - no client can match".into(), "find_player_flags", false));
            }
            if flags.contains('h') && flags.contains('i') {
                issues.push(iss(lineno, "find_player flags 'h' (exclude bots) and 'i' (exclude humans) together - no client can match".into(), "find_player_flags", false));
            }
        }

        // --- read_data bounds ---
        if config.enabled("read_data_bounds")
            && let Some(caps) = RE_REGISTER_EVENT_CB.captures(raw_lines.get(i).copied().unwrap_or(line))
        {
            let event = caps.get(1).unwrap().as_str();
            let cb = caps.get(2).unwrap().as_str();
            if let Some((_, count)) = EVENT_ARGS.iter().find(|(e, _)| *e == event) {
                let body = find_function_body_in(lines, cb);
                if !body.is_empty() {
                    let cb_start = lines
                        .iter()
                        .position(|l| l.contains(&format!("public {}", cb)))
                        .unwrap_or(i);
                    for m in RE_READ_DATA_INDEX.captures_iter(&body) {
                        let idx: usize = m.get(1).unwrap().as_str().parse().unwrap_or(0);
                        if idx == 0 || idx > *count {
                            let line = cb_start + body[..m.get(0).unwrap().start()].matches('\n').count() + 1;
                            issues.push(iss(
                                line,
                                format!("read_data({}) is out of range for {} (valid arguments are 1..{})", idx, event, count),
                                "read_data_bounds",
                                false,
                            ));
                        }
                    }
                }
            }
        }

        // --- global shadowing ---
        if config.enabled("global_shadowing") && depth_before[i] > 0
            && let Some(caps) = RE_LOCAL_NEW.captures(san) {
            let name = caps.get(1).unwrap().as_str();
            if globals.contains(name) {
                issues.push(iss(lineno, format!("local 'new {}' shadows the global (warning 219) - writes never reach the global", name), "global_shadowing", false));
            }
        }

        // --- ZP50 ---
        if config.enabled("zp50_register_return") && RE_ZP_REG_STMT.is_match(san) {
            issues.push(iss(lineno, "registration id discarded; it is the only handle to filter select_pre/forwards for YOUR item/class - assign it to a global".into(), "zp50_register_return", false));
        }

        if config.enabled("zp50_get_in_init") && RE_ZP_GET_INIT.is_match(san)
            && enclosing_function_name(lines, i, &function_names).as_deref() == Some("plugin_init") {
            issues.push(iss(lineno, "zp50 query natives in plugin_init hit 'Invalid Array Handle' when plugin load order puts you before the core - query in plugin_cfg or forwards".into(), "zp50_get_in_init", false));
        }

        if config.enabled("zp_fw_attacker_guard") && let Some(caps) = RE_ZP_FW_INFECT.captures(san) {
            let attacker = caps.get(1).unwrap().as_str().to_string();
            let body = enclosing_body(lines, i);
            let body_sq = squash(&body);
            let uses = uses_player_native_on(&body, &attacker)
                || body_sq.contains(&format!("zp_ammopacks_set({}", attacker))
                || body_sq.contains(&format!("zp_ammopacks_get({}", attacker))
                || body_sq.contains(&format!("get_user_name({},", attacker));
            let guarded = has_guard(&body, &attacker)
                || body_sq.contains(&format!("!{}", attacker))
                || body_sq.contains(&format!("if({})", attacker))
                || body_sq.contains(&format!("if({}&&", attacker));
            if uses && !guarded {
                issues.push(iss(lineno, format!("zp_fw_core_infect/cure '{}' is 0 for gamemode/admin/console infections (documented) - guard before player natives or it errors every round start", attacker), "zp_fw_attacker_guard", false));
            }
        }

        if config.enabled("zp_menu_text_add_outside_select_pre") && let Some(caps) = RE_ZP_MENU_TEXT_ADD.captures(san) {
            let native = caps.get(1).unwrap().as_str();
            let expected_fw = match native {
                "zp_class_zombie_menu_text_add" => "zp_fw_class_zombie_select_pre",
                "zp_class_human_menu_text_add" => "zp_fw_class_human_select_pre",
                _ => "zp_fw_items_select_pre",
            };
            let caller = enclosing_function_name(lines, i, &function_names);
            // resolved one level deep: a local helper called from the matching select_pre
            // forward (e.g. check_zombie_limit(id, classid) invoked from
            // zp_fw_class_zombie_select_pre) counts as inside it, same idiom as
            // task_entity_not_validated's local-helper resolution.
            let in_expected_fw = caller.as_deref() == Some(expected_fw) || caller.is_some_and(|f| {
                lines.iter().position(|l| l.contains(&format!("public {}(", expected_fw)))
                    .map(|fw_line| squash(&enclosing_body(lines, fw_line)).contains(&format!("{}(", f)))
                    .unwrap_or(false)
            });
            if !in_expected_fw {
                issues.push(iss(lineno, format!("{}() only affects the menu entry AMXX is currently building, which exists only while {}() is running (doc: \"use this on the class/item select pre forward\") - called outside it, the text is silently dropped", native, expected_fw), "zp_menu_text_add_outside_select_pre", false));
            }
        }

        if config.enabled("zp_select_pre_filter") && let Some(caps) = RE_ZP_SELECT_PRE.captures(san) {
            let param = caps.get(1).unwrap().as_str();
            let body = enclosing_body(lines, i);
            let body_sq = squash(&body);
            let restrictive = body_sq.contains("ZP_ITEM_NOT_AVAILABLE") || body_sq.contains("ZP_ITEM_DONT_SHOW")
                || body_sq.contains("ZP_CLASS_NOT_AVAILABLE") || body_sq.contains("ZP_CLASS_DONT_SHOW");
            // referencing the param at all (cost lookup, comparison, ...) counts as filtering;
            // the bug is ignoring it entirely (manager plugins legitimately apply to all items)
            let refs = count_ident(&body, param);
            if restrictive && refs < 2 {
                issues.push(iss(lineno, format!("select_pre returns a restrictive ZP_* without ever using '{}' - the max across plugins wins, this blocks/hides EVERY item/class server-wide", param), "zp_select_pre_filter", false));
            }
        }

        if config.enabled("zp_select_pre_return") {
            if RE_ZP_SELECT_PRE.is_match(san) {
                let body_sq = squash(&enclosing_body(lines, i));
                // PLUGIN_CONTINUE (=0) aliases ZP_*_AVAILABLE and is harmless
                if body_sq.contains("returnPLUGIN_HANDLED") {
                    issues.push(iss(lineno, "select_pre forwards use ZP_ITEM_*/ZP_CLASS_* return constants; PLUGIN_HANDLED (=1) accidentally means NOT_AVAILABLE".into(), "zp_select_pre_return", false));
                }
            }
            if RE_ZP_CORE_PRE.is_match(san) {
                let body_sq = squash(&enclosing_body(lines, i));
                if body_sq.contains("returnZP_ITEM_") || body_sq.contains("returnZP_CLASS_") {
                    issues.push(iss(lineno, "zp_fw_core_*_pre is blocked with PLUGIN_HANDLED, not ZP_ITEM_*/ZP_CLASS_* constants".into(), "zp_select_pre_return", false));
                }
            }
        }

        // --- forward contracts ---
        if config.enabled("client_command_handled") && RE_PUBLIC_HANDLED.is_match(san)
            && enclosing_function_name(lines, i, &function_names).as_deref() == Some("client_command") {
            issues.push(iss(lineno, "PLUGIN_HANDLED in client_command also starves other plugins' handlers - use PLUGIN_HANDLED_MAIN (amxconst.inc documents this exact case)".into(), "client_command_handled", false));
        }

        if config.enabled("client_connect_actions") && enclosing_function_name(lines, i, &function_names).as_deref() == Some("client_connect") {
            for nat in ["client_print(", "show_menu(", "set_user_", "cs_set_user_", "give_item("] {
                if san.contains(nat) {
                    issues.push(iss(lineno, "client_connect is 'too early to do anything that directly affects the client' (official docs) - move to client_putinserver".into(), "client_connect_actions", false));
                    break;
                }
            }
        }

        // --- dynamic handle ownership ---
        // cellarray/celltrie/datapack docs: "plugins are responsible for freeing all handles
        // they acquire ... failing to free them results in the plugin and AMXX leaking memory".
        // A handle created in a LOCAL (`new`) and never destroyed in the same function leaks on
        // every call - globals are excluded, they are the legitimate plugin-lifetime pattern.
        // A `new` at brace depth 0 is a global: the plugin-lifetime pattern is
        // legitimate (free it in plugin_end, which this rule cannot see from
        // here), so only locals are reported.
        if config.enabled("handle_leak") && depth_before[i] > 0
            && let Some(caps) = RE_HANDLE_NEW.captures(san)
        {
            let var = caps.get(1).unwrap().as_str();
            let create = caps.get(2).unwrap().as_str();
            // `fopen_close` already owns the no-fclose-at-all case.
            let Some(destroy) = handle_destructor(create) else { continue };
            let body_sq = squash(&enclosing_body(lines, i));
            // `return h` / `f(x, h)` hand the handle to the caller or to another container -
            // ownership leaves this function and the destroy belongs elsewhere.
            // Ownership leaves the function on `return h`, when `h` is passed to
            // another call, and when it is stored in a global/array (`g = h`).
            let assigned_out = is_assigned_out(&body_sq, var);
            let escapes = body_sq.contains(&format!("return{}", var))
                || body_sq.contains(&format!(",{})", var))
                || body_sq.contains(&format!(",{},", var))
                || assigned_out;
            if create != "fopen"
                && !body_sq.contains(&format!("{}({})", destroy, var))
                && !escapes
            {
                issues.push(iss(lineno, format!("{}() handle '{}' is never freed with {}({}) in this function - the plugin leaks memory on every call", create, var, destroy, var), "handle_leak", false));
            }
        }

        // A handle freed on the straight-line path but leaked on an early
        // `return` is invisible to `handle_leak` (which only asks whether the
        // destroy exists at all). This is the path-aware companion: a return
        // before the destroy, unless it is the canonical invalid-handle guard
        // (`if (!h) return`).
        if config.enabled("resource_leak_on_return") && depth_before[i] > 0
            && let Some(caps) = RE_HANDLE_NEW.captures(san)
        {
            let var = caps.get(1).unwrap().as_str();
            let destroy = handle_destructor(caps.get(2).unwrap().as_str());
            if let Some(destroy) = destroy {
                let base_depth = depth_before[i];
                for j in i + 1..sanitized.len() {
                    if depth_before[j] < base_depth { break; }
                    let later = &sanitized[j].0;
                    if squash(later).contains(&format!("{}({})", destroy, var)) { break; }
                    let lt = later.trim_start().trim_start_matches(['}', ' ', '\t']);
                    if !lt.contains("return") { continue; }
                    let prev = sanitized[..j]
                        .iter()
                        .rev()
                        .map(|(s, _)| s.as_str())
                        .find(|s| !s.trim().is_empty() && s.trim() != "{")
                        .unwrap_or("");
                    // A previous-line guard only explains a bare `return`; an
                    // `if (cond) return` carries its own condition.
                    let guard_prev = if lt.starts_with("return") { prev } else { "" };
                    if guarded_invalid_return(later, guard_prev, var) { continue; }
                    // SQL failure branches (`if (sql == Empty_Handle)`) commonly
                    // fall back to a file without freeing the handles; treat the
                    // whole failure path as intentional rather than a leak.
                    if lines[..j].iter().any(|l| {
                        let s = squash(l);
                        s.contains("==Empty_Handle") || s.contains("==INVALID_HANDLE")
                    }) {
                        continue;
                    }
                    issues.push(iss(
                        j + 1,
                        format!("{}() handle '{}' is freed later, but this return leaves the function before {}({}) - the handle leaks on this path", caps.get(2).unwrap().as_str(), var, destroy, var),
                        "resource_leak_on_return",
                        false,
                    ));
                    break;
                }
            }
        }

        // Freeing a handle invalidates the variable (ArrayDestroy/TrieDestroy even zero it by
        // reference "to aid in preventing accidental usage after destroy") - any later use in
        // the same function hits handle 0 -> run time error 10 (native error).
        if config.enabled("handle_use_after_destroy") && let Some(caps) = RE_HANDLE_DESTROY.captures(san) {
            let var = caps.get(2).unwrap().as_str();
            // Walk the rest of the enclosing function (depth returns to 0 at its closing brace).
            // Only straight-line code counts: a use at a DIFFERENT brace depth, or after a
            // case/default/else, is on another control-flow path (the ubiquitous safe idiom is
            // `if (item == MENU_EXIT) menu_destroy(menu)` followed by the non-exit path).
            for (j, (later, _)) in sanitized.iter().enumerate().skip(i + 1) {
                if depth_before[j] == 0 { break; }
                if depth_before[j] < depth_before[i] { break; }
                let lt = later.trim_start().trim_start_matches(['}', ' ', '\t']);
                if lt.starts_with("case") || lt.starts_with("default") || lt.starts_with("else") { break; }
                // control left this path before the use (`menu_destroy(m); return`, then another
                // branch that legitimately still owns its own handle)
                if lt.starts_with("return") && depth_before[j] <= depth_before[i] { break; }
                if has_handle_reassign(later, var) { break; }
                if depth_before[j] != depth_before[i] { continue; }
                if has_handle_arg_use(later, var) {
                    issues.push(iss(j + 1, format!("'{}' is used after {}({}) freed it on line {} - the handle is 0/dangling here (run time error 10: native error)", var, caps.get(1).unwrap().as_str(), var, lineno), "handle_use_after_destroy", false));
                    break;
                }
            }
        }

        // A repeating task ("b") keyed by a player index outlives the player: after a disconnect
        // it keeps firing on an empty slot (run time error 10 / actions on the next occupant).
        if config.enabled("task_no_remove") && !raw_sq.contains("remove_task(") {
            for args in extract_call_args(line, "set_task").into_iter().chain(extract_call_args(line, "set_task_ex")) {
                let repeats = args.get(5).is_some_and(|f| f.contains('b') || f.contains("SetTask_Repeat"));
                let Some(taskid) = args.get(2).map(|a| a.trim()) else { continue };
                if repeats && RE_TASK_ID_PLAYER.is_match(taskid) {
                    issues.push(iss(lineno, format!("repeating task keyed by player '{}' is never cancelled - this file has no remove_task() at all, so it keeps firing after the player disconnects (run time error 10 / acts on the next occupant of the slot)", taskid), "task_no_remove", false));
                }
            }
        }

        // random_num()'s upper bound is inclusive: random_num(0, sizeof arr) can return
        // sizeof arr, one past the last valid index (run time error 4).
        if config.enabled("random_num_bound") && let Some(caps) = RE_RANDOM_NUM_BOUND.captures(san) {
            let bound = caps.get(1).unwrap().as_str().trim();
            issues.push(iss(lineno, format!("random_num()'s upper bound is INCLUSIVE - '{}' can return one past the last index (run time error 4: index out of bounds); use {} - 1", bound, bound), "random_num_bound", false));
        }

        // Message arguments start at 1 (amxmodx/messages.cpp: `index < 1 || index > m_CurParam`
        // -> "Invalid message argument"), so a literal 0 always throws.
        if config.enabled("msg_arg_index") && let Some(caps) = RE_MSG_ARG_INDEX.captures(san) {
            let idx: i64 = caps.get(2).unwrap().as_str().parse().unwrap_or(1);
            if idx < 1 {
                issues.push(iss(lineno, format!("{}({}) - message arguments are 1-based; amxmodx rejects anything below 1 with \"Invalid message argument\" (run time error 10)", caps.get(1).unwrap().as_str(), idx), "msg_arg_index", false));
            }
        }

        // The HL message protocol writes fixed-width fields; a wider literal is truncated on
        // the wire, so the client receives a different number than the code says.
        if config.enabled("write_literal_range") && let Some(caps) = RE_WRITE_LITERAL.captures(san) {
            let kind = caps.get(1).unwrap().as_str();
            let value: i64 = caps.get(2).unwrap().as_str().parse().unwrap_or(0);
            // -1..-128 stay legal for byte: they are the usual way of writing 0xFF-style flags.
            let (lo, hi) = match kind { "byte" => (-128, 255), "char" => (-128, 127), _ => (-32768, 32767) };
            if value < lo || value > hi {
                issues.push(iss(lineno, format!("write_{}({}) does not fit the {}-field of the message protocol ({}..{}) - the value is truncated on the wire; use the next wider write_* instead", kind, value, kind, lo, hi), "write_literal_range", false));
            }
        }

        // `sizeof buf` as a max-chars length is one cell too many: set_amxstring writes up to
        // `max` characters AND a terminator, so the write runs one cell past the array.
        if config.enabled("sizeof_string_len") {
            let sites = sizeof_len_sites(line);
            // `zplint fix` rewrites the first site of a line, so one unsized buffer blocks them all.
            let fixable = !sites.iter().any(|(_, buf, _)| is_unsized_param(&param_lists[i], buf));
            for (native, buf, sizeof_text) in sites {
                if is_unsized_param(&param_lists[i], &buf) {
                    issues.push(iss(lineno, format!("{}() gets '{}' as its length, but '{}[]' is a parameter of unknown size, so that is 0 - pass the buffer length to the function as another parameter", native, sizeof_text, buf), "sizeof_string_len", false));
                    continue;
                }
                issues.push(iss(lineno, format!("{}() writes up to '{}' characters plus a terminator, so sizeof overruns {} by one cell - string.inc's contract is charsmax({})", native, sizeof_text, buf, buf), "sizeof_string_len", fixable));
            }
        }

        // The cstrike module re-applies the model by itself; calling cs_set_user_model per frame
        // is pure overhead, and the legacy userinfo-based model change historically got clients
        // kicked with svc_bad.
        if config.enabled("cs_model_hotpath") && RE_CS_SET_MODEL.is_match(san)
            && (in_loop[i] || enclosing_function_name(lines, i, &function_names)
                .is_some_and(|f| RE_PER_FRAME_FN.is_match(&f))) {
            issues.push(iss(lineno, "cs_set_user_model() in a per-frame callback/loop - the cstrike module re-applies the model automatically, and per-frame userinfo model changes historically kicked clients with svc_bad; set it once on spawn/infect".into(), "cs_model_hotpath", false));
        }

        // EngFunc_AllocString allocates from the map hunk on every call (never reused, freed
        // only on map change) - per-frame use exhausts it: "Hunk_Alloc: failed on N bytes".
        if config.enabled("allocstring_hotpath") && RE_ALLOC_STRING.is_match(san) {
            let hot = in_loop[i]
                || enclosing_function_name(lines, i, &function_names)
                    .is_some_and(|f| RE_PER_FRAME_FN.is_match(&f));
            if hot {
                issues.push(iss(lineno, "EngFunc_AllocString allocates from the map hunk on EVERY call (even for an identical string) and is only freed on map change - calling it per frame/per loop iteration ends in 'Hunk_Alloc: failed'; cache the handle in a static".into(), "allocstring_hotpath", false));
            }
        }

        // --- unreachable code ---
        if config.enabled("unreachable_code") && !san.contains('}')
            && (san_trim == "return" || (san_trim.starts_with("return") && san_trim[6..].starts_with([' ', ';', '\t']))) {
            let prev = lines[..i].iter().rev().find(|l| !l.trim().is_empty()).map(|l| l.trim()).unwrap_or("");
            let prev_is_branch = (prev.starts_with("if") || prev.starts_with("else") || prev.starts_with("for") || prev.starts_with("while") || prev.starts_with("case") || prev.starts_with("default")) && !prev.contains('{');
            if !prev_is_branch
                && let Some(next) = lines[i + 1..].iter().find(|l| !l.trim().is_empty()) {
                let nt = next.trim();
                // a top-level declaration after the return means the return was a
                // braceless function body, not dead code
                let top_level_decl = ["public ", "stock ", "static ", "forward ", "native ", "new ", "enum"]
                    .iter().any(|kw| nt.starts_with(kw));
                if !nt.starts_with('}') && !nt.starts_with("case") && !nt.starts_with("default")
                    && !nt.starts_with('#') && !nt.starts_with("//") && !nt.starts_with("else")
                    && !nt.starts_with('*') && !nt.starts_with('{') && !top_level_decl {
                    issues.push(iss(lineno, "code after an unconditional return never runs (warning 225)".into(), "unreachable_code", false));
                }
            }
        }

        // --- cvar_pointer_null ---
        if config.enabled("cvar_pointer_null")
            && depth_before[i] > 0
            && !san_trim.starts_with("if")
            && !san_trim.starts_with("while")
            && !san_trim.starts_with("else")
            && let Some(caps) = RE_CVAR_PTR_ASSIGN.captures(san)
        {
            let var = caps.get(1).unwrap().as_str();
            if san_trim.starts_with("new ") || !globals.contains(var) {
                let body = enclosing_body(lines, i);
                let body_sq = squash(&body);
                let derefs = RE_PCVAR_DEREF
                    .captures_iter(&body)
                    .any(|c| c.get(1).is_some_and(|m| m.as_str() == var));
                if derefs {
                    let flat = body_sq.replace('\n', "");
                    let checked = [
                        format!("if({})", var),
                        format!("if(!{})", var),
                        format!("if({}&&", var),
                        format!("if({}||", var),
                        format!("if(!{}&&", var),
                        format!("if(!{}||", var),
                        format!("&&{})", var),
                        format!("&&!{})", var),
                        format!("&&{}&&", var),
                        format!("&&!{}&&", var),
                        format!("||{})", var),
                        format!("||!{})", var),
                        format!("||{}||", var),
                        format!("||!{}||", var),
                        format!("{}==0", var),
                        format!("0=={}", var),
                        format!("{}!=0", var),
                        format!("0!={}", var),
                        format!("{}>0", var),
                        format!("0<{}", var),
                        format!("{}<1", var),
                        format!("{}<=0", var),
                        format!("0>={}", var),
                        format!("{}>=1", var),
                        format!("1<={}", var),
                        format!("{}?", var),
                        format!("{}==INVALID_HANDLE", var),
                        format!("{}!=INVALID_HANDLE", var),
                    ]
                    .iter()
                    .any(|p| flat.contains(p));
                    if !checked {
                        issues.push(iss(
                            lineno,
                            format!("get_cvar_pointer() result '{}' is passed to pcvar natives without checking for 0 (invalid cvar pointer causes runtime error)", var),
                            "cvar_pointer_null",
                            false,
                        ));
                    }
                }
            }
        }

        // --- path_traversal ---
        if config.enabled("path_traversal") && depth_before[i] > 0 {
            let mut reported_vars: HashSet<String> = HashSet::new();
            for &(native, arg_idx) in PATH_TRAVERSAL_SINKS {
                for args in extract_call_args(san, native) {
                    let Some(arg) = args.get(arg_idx).map(|s| s.trim()) else { continue };
                    if !RE_IDENT_ONLY.is_match(arg) || reported_vars.contains(arg) {
                        continue;
                    }
                    let body = enclosing_body(lines, i);
                    let body_sq = squash(&body);
                    let direct_taint = is_user_controlled_for_path(&body_sq, arg);
                    let formatted_taint = !direct_taint
                        && (extract_call_args(&body, "format")
                            .into_iter()
                            .chain(extract_call_args(&body, "formatex"))
                            .any(|fargs| {
                                fargs.first().is_some_and(|d| d.trim() == arg)
                                    && fargs.iter().skip(3).any(|a| {
                                        let t = a.trim();
                                        RE_IDENT_ONLY.is_match(t)
                                            && is_user_controlled_for_path(&body_sq, t)
                                    })
                            })
                            || extract_call_args(&body, "copy").into_iter().any(|cargs| {
                                cargs.first().is_some_and(|d| d.trim() == arg)
                                    && cargs.get(2).is_some_and(|a| {
                                        let t = a.trim();
                                        RE_IDENT_ONLY.is_match(t)
                                            && is_user_controlled_for_path(&body_sq, t)
                                    })
                            }));
                    if (direct_taint || formatted_taint) && !has_path_traversal_check(&body, &body_sq) {
                        reported_vars.insert(arg.to_string());
                        issues.push(iss(
                            lineno,
                            format!("{}() path '{}' derives from player input without traversal checks ('..', '/', '\\\\', replace/contain) - crafted input can escape the intended directory", native, arg),
                            "path_traversal",
                            false,
                        ));
                    }
                }
            }
        }
    }

    // ---------- file-level post-passes ----------

    if config.enabled("sql_thread_signature") {
        let mut checked_handlers: HashSet<(usize, String)> = HashSet::new();
        for raw_line in &raw_lines {
            for args in extract_call_args(raw_line, "SQL_ThreadQuery") {
                let Some(arg1) = args.get(1).map(|s| s.trim()) else { continue };
                if !(arg1.len() >= 2 && arg1.starts_with('"') && arg1.ends_with('"')) {
                    continue;
                }
                let handler = &arg1[1..arg1.len() - 1];
                if !RE_IDENT_ONLY.is_match(handler) {
                    continue;
                }
                if let Some((def_line, param_count)) =
                    handler_def_param_count(lines, &sanitized, handler)
                    && param_count > 7
                    && checked_handlers.insert((def_line, handler.to_string()))
                {
                    issues.push(iss(
                        def_line,
                        format!("SQL_ThreadQuery handler '{}' declares {} parameters, but SQL_ThreadQuery forwards at most 7 (failstate, Handle:query, error[], errnum, data[], size, Float:queuetime)", handler, param_count),
                        "sql_thread_signature",
                        false,
                    ));
                }
            }
        }
    }

    if config.enabled("unbalanced_preprocessor") {
        let mut stack: Vec<usize> = Vec::new();
        let mut else_seen: Vec<bool> = Vec::new();
        for (i, (san, _)) in sanitized.iter().enumerate() {
            let Some(caps) = RE_PP_DIRECTIVE.captures(san) else { continue };
            match caps.get(1).unwrap().as_str() {
                "if" | "ifdef" | "ifndef" => { stack.push(i + 1); else_seen.push(false); }
                "else" => {
                    if stack.is_empty() {
                        issues.push(iss(i + 1, "#else without an open #if (error 026)".into(), "unbalanced_preprocessor", false));
                    } else if let Some(seen) = else_seen.last_mut() {
                        if *seen {
                            issues.push(iss(i + 1, "multiple #else in one #if block (error 060)".into(), "unbalanced_preprocessor", false));
                        }
                        *seen = true;
                    }
                }
                "elseif" => {
                    if stack.is_empty() {
                        issues.push(iss(i + 1, "#elseif without an open #if (error 026)".into(), "unbalanced_preprocessor", false));
                    } else if else_seen.last() == Some(&true) {
                        issues.push(iss(i + 1, "#elseif after #else (error 061)".into(), "unbalanced_preprocessor", false));
                    }
                }
                "endif" => {
                    if stack.pop().is_none() {
                        issues.push(iss(i + 1, "#endif without an open #if (error 026)".into(), "unbalanced_preprocessor", false));
                    }
                    else_seen.pop();
                }
                _ => {}
            }
        }
        for open_line in stack {
            issues.push(iss(open_line, "#if opened here is never closed with #endif".into(), "unbalanced_preprocessor", false));
        }
    }

    // Brace balance: skip when the file uses #else (branches may intentionally unbalance).
    // Only report when the file ends unbalanced - a transient negative that recovers by
    // EOF means our line model missed something, not that the code is broken.
    if config.enabled("unbalanced_braces") && !sanitized.iter().any(|(s, _)| s.trim_start().starts_with("#else")) {
        let mut depth = 0i32;
        let mut last_open = 0usize;
        let mut first_negative = 0usize;
        for (i, (san, _)) in sanitized.iter().enumerate() {
            for c in san.chars() {
                match c {
                    '{' => { depth += 1; last_open = i + 1; }
                    '}' => {
                        depth -= 1;
                        if depth < 0 && first_negative == 0 { first_negative = i + 1; }
                    }
                    _ => {}
                }
            }
        }
        if depth < 0 {
            issues.push(iss(first_negative.max(1), "unmatched closing brace (error 054); every function below this line will also fail (error 010/004)".into(), "unbalanced_braces", false));
        } else if depth > 0 {
            issues.push(iss(last_open, format!("{} unclosed brace(s) at end of file (error 030: compound statement not closed)", depth), "unbalanced_braces", false));
        }
    }

    if config.enabled("forward_arity") {
        for caps in RE_FWD_ZERO_ARG.captures_iter(raw_clean) {
            let lineno = raw_clean[..caps.get(0).unwrap().start()].matches('\n').count() + 1;
            issues.push(iss(lineno, format!("{}() takes no parameters (error 025: heading differs from prototype)", caps.get(1).unwrap().as_str()), "forward_arity", false));
        }
        for caps in RE_FWD_ONE_ARG.captures_iter(raw_clean) {
            let params = caps.get(2).unwrap().as_str();
            let count = if params.trim().is_empty() { 0 } else { params.split(',').count() };
            if count != 1 {
                let lineno = raw_clean[..caps.get(0).unwrap().start()].matches('\n').count() + 1;
                issues.push(iss(lineno, format!("{}(id) takes exactly 1 parameter, found {} (error 025)", caps.get(1).unwrap().as_str(), count), "forward_arity", false));
            }
        }
    }

    if config.enabled("player_array_32") {
        for (decl_line, name) in &player32 {
            if has_player_index_use(raw_clean, name) {
                issues.push(iss(*decl_line, format!("'{}[32]' is indexed by a player id (1..32) - slot 32 overflows on a full server (run time error 4); declare [33] / [MAX_PLAYERS + 1]", name), "player_array_32", false));
            }
        }
    }

    if config.enabled("model_not_precached") {
        let precached: HashSet<&str> = RE_PRECACHE_MODEL_LIT.captures_iter(raw_clean)
            .map(|c| c.get(1).unwrap().as_str()).collect();
        static RE_STOCK_MODEL: LazyLock<Regex> = LazyLock::new(|| {
            // standard game content (w_/v_/p_ weapon models at models/ root) is
            // precached by the engine itself
            Regex::new(r"^models/[wvp]_\w+\.mdl$").unwrap()
        });
        for caps in RE_SET_MODEL_LIT.captures_iter(raw_clean) {
            let model = caps.get(1).unwrap().as_str();
            if model.ends_with(".mdl") && !precached.contains(model) && !RE_STOCK_MODEL.is_match(model) {
                let lineno = raw_clean[..caps.get(0).unwrap().start()].matches('\n').count() + 1;
                issues.push(iss(lineno, format!("model \"{}\" is set but never precached in this file - fatal 'SV_ModelIndex: model not precached' if no other plugin precaches it", model), "model_not_precached", false));
            }
        }
    }

    if config.enabled("entity_leak") && RE_CREATE_ENT_ANY.is_match(raw_clean) && !RE_REMOVE_ENT_ANY.is_match(raw_clean)
        && let Some(m) = RE_CREATE_ENT_ANY.find(raw_clean) {
            let lineno = raw_clean[..m.start()].matches('\n').count() + 1;
            issues.push(iss(lineno, "entities are created but never removed anywhere in this file - edicts accumulate until fatal 'ED_Alloc: no free edicts'".into(), "entity_leak", false));
        }

    if config.enabled("callback_not_defined") {
        // register_event / register_forward / RegisterHam / register_think /
        // register_touch / register_impulse / register_logevent are the other
        // registration families; the callback is the quoted string in a
        // family-specific position, captured by RE_CALLBACK_MORE.
        let raw_nc_sq = LazyCell::new(|| squash(raw_nc));
        let more = RE_CALLBACK_MORE
            .iter()
            .flat_map(|re| re.captures_iter(raw_nc));
        for caps in RE_CALLBACK_STR
            .captures_iter(raw_nc)
            .chain(more)
        {
            let cb = caps.get(2).unwrap().as_str();
            if function_names.iter().any(|f| f == cb) { continue; }
            // RegisterHam/register_event string args can be event/class names, not callbacks;
            // only flag identifiers that look like function names and are truly absent.
            if !raw_nc_sq.contains(&format!("{}(", cb)) {
                let native = caps.get(1).unwrap().as_str();
                let lineno = raw_nc[..caps.get(0).unwrap().start()].matches('\n').count() + 1;
                issues.push(iss(lineno, format!("{} callback \"{}\" has no function definition in this file - plugin fails at load with 'function not found'", native, cb), "callback_not_defined", false));
            }
        }
    }

    // newmenus.inc: "The handler function should always return PLUGIN_HANDLED
    // to block any old menu handlers from potentially feeding on the menu,
    // unless that is the desired functionality." A handler that returns
    // PLUGIN_CONTINUE lets legacy show_menu handlers act on the same key press.
    if config.enabled("menu_handler_handled") {
        for caps in RE_MENU_CREATE_HANDLER.captures_iter(raw_nc) {
            let cb = caps.get(1).unwrap().as_str();
            let body = find_function_body_in(lines, cb);
            if body.is_empty() || body.contains("PLUGIN_HANDLED") { continue; }
            let lineno = raw_nc[..caps.get(0).unwrap().start()].matches('\n').count() + 1;
            issues.push(iss(
                lineno,
                format!("menu_create handler \"{}\" never returns PLUGIN_HANDLED - newmenus.inc says it should, or old show_menu handlers can also consume the selection", cb),
                "menu_handler_handled",
                false,
            ));
        }
    }

    // amxmodx.inc get_user_msgid(): "On first server start, this function will
    // return 0 if used inside plugin_precache()." Sending message id 0 is not a
    // valid client message - hooks registered from precache silently miss.
    if config.enabled("get_user_msgid_in_precache") {
        for (i, (san, _)) in sanitized.iter().enumerate() {
            if !san.contains("get_user_msgid(") { continue; }
            if enclosing_function_name(lines, i, &function_names).as_deref() != Some("plugin_precache") {
                continue;
            }
            issues.push(iss(
                i + 1,
                "get_user_msgid() inside plugin_precache() returns 0 on the first server start (amxmodx.inc) - cache message ids in plugin_init, or hook RegUserMsg".into(),
                "get_user_msgid_in_precache",
                false,
            ));
        }
    }

    // Duplicate includes are harmless to the compiler (include guards) but
    // they hide an organise-includes pass gone wrong and slow every compile.
    if config.enabled("duplicate_include") {
        let mut seen: HashSet<String> = HashSet::new();
        for (i, line) in raw_nc.lines().enumerate() {
            let Some(caps) = RE_INCLUDE_LINE.captures(line) else { continue };
            let name = caps.get(1).unwrap().as_str().trim().trim_end_matches(".inc").to_lowercase();
            if !seen.insert(name.clone()) {
                issues.push(iss(
                    i + 1,
                    format!("#include <{}> is already included above - remove the duplicate (include guards make it a no-op, but it hides an organise-includes mistake)", name),
                    "duplicate_include",
                    false,
                ));
            }
        }
    }

    // sc2.c accepts a fixed pragma vocabulary; anything else is warning 207 and
    // is ignored, so a typo silently loses the setting it was meant to apply.
    if config.enabled("unknown_pragma") {
        for (i, (san, _)) in sanitized.iter().enumerate() {
            let Some(caps) = RE_PRAGMA_NAME.captures(san) else { continue };
            let name = caps.get(1).unwrap().as_str();
            if KNOWN_PRAGMAS.contains(&name) { continue; }
            issues.push(iss(
                i + 1,
                format!("#pragma {} is not an amxxpc pragma (warning 207: unknown #pragma) - it is ignored", name),
                "unknown_pragma",
                false,
            ));
        }
    }

    // amxxpc warning 223: sizeof on a scalar is always 1. Almost always a
    // confusion with an array/parameter of the same name.
    if config.enabled("sizeof_scalar") {
        for (i, (san, _)) in sanitized.iter().enumerate() {
            let Some(caps) = RE_SIZEOF_NAME.captures(san) else { continue };
            let name = caps.get(1).unwrap().as_str();
            if !scalars.contains(name) { continue; }
            issues.push(iss(
                i + 1,
                format!("sizeof {} is always 1 - '{}' is a scalar, not an array (warning 223: redundant sizeof)", name, name),
                "sizeof_scalar",
                false,
            ));
        }
    }

    if config.enabled("deathmsg_killer_guard") {
        for caps in RE_DEATHMSG_REG.captures_iter(raw_clean) {
            let cb = caps.get(1).unwrap().as_str();
            let body = find_function_body_in(lines, cb);
            if body.is_empty() { continue; }
            if let Some(vcaps) = RE_READ_DATA1.captures(&body) {
                let var = vcaps.get(1).unwrap().as_str().to_string();
                let body_sq = squash(&body);
                let used = body_sq.contains(&format!("[{}]", var))
                    || body_sq.contains(&format!("get_user_name({},", var))
                    || uses_player_native_on(&body, &var);
                let guarded = has_guard(&body, &var)
                    || body_sq.contains(&format!("!{}", var))
                    || body_sq.contains(&format!("if({})", var))
                    || body_sq.contains(&format!("if({}&&", var));
                if used && !guarded {
                    let lineno = raw_clean[..caps.get(0).unwrap().start()].matches('\n').count() + 1;
                    issues.push(iss(lineno, format!("DeathMsg killer '{}' (read_data(1)) is 0 for fall/acid/world deaths - guard before using it as index/player", var), "deathmsg_killer_guard", false));
                }
            }
        }
    }

    if config.enabled("remove_entity_in_damage_hook") {
        for caps in RE_HAM_DMG_CB.captures_iter(raw_clean) {
            let cb = caps.get(2).unwrap().as_str();
            let body = find_function_body_in(lines, cb);
            if body.is_empty() { continue; }
            // The safe fix moves remove_entity() into a separate set_task callback, so a
            // hook body that still calls it directly is the crash-prone synchronous case.
            if RE_SYNC_REMOVE_ENT.is_match(&body) {
                let lineno = raw_clean[..caps.get(0).unwrap().start()].matches('\n').count() + 1;
                issues.push(iss(lineno, format!("remove_entity() runs synchronously inside the Ham_TakeDamage callback \"{}\" - multi-pellet weapons (shotgun) free the edict mid-FireBullets and later pellets deref it -> server freeze; defer via set_task or set pev_flags FL_KILLME", cb), "remove_entity_in_damage_hook", false));
            }
        }
    }

    // hamsandwich.inc on ExecuteHamB: "Be very careful about recursion" - it re-fires every
    // registered hook of that function, including the one currently running. Calling it on the
    // same Ham_ inside its own callback is an unbounded loop -> run time error 3 (stack error)
    // and, on the damage path, a server crash. EnableHamForward/DisableHamForward around the
    // call is the documented escape hatch, so a body that uses them is not flagged.
    if config.enabled("ham_recursion") {
        let hooks: Vec<(String, String)> = RE_REGISTERHAM_ANY.captures_iter(raw_clean)
            .map(|c| (c.get(1).unwrap().as_str().to_string(), c.get(2).unwrap().as_str().to_string()))
            .collect();
        if !hooks.is_empty() {
            for (i, (san, _)) in sanitized.iter().enumerate() {
                let Some(caps) = RE_EXECUTE_HAM_B.captures(san) else { continue };
                let ham = caps.get(1).unwrap().as_str();
                let Some(func) = enclosing_function_name(lines, i, &function_names) else { continue };
                if !hooks.iter().any(|(h, cb)| h == ham && *cb == func) { continue; }
                let body = enclosing_body(lines, i);
                if body.contains("DisableHamForward") || body.contains("EnableHamForward") { continue; }
                // Hand-rolled re-entry guard: a flag raised around the call and tested on the
                // way in (`if (g_Reflecting) return` ... `g_Reflecting = true; ExecuteHamB(..)`).
                // It bounds the recursion at one level, which is the whole point of the rule.
                // The test is usually folded into a compound early-return
                // (`if (g_Reflecting || !is_user_alive(victim)) return`), so look for the flag
                // anywhere in a condition rather than for a bare `if (flag)`.
                let body_sq = squash(&body);
                if RE_BOOL_FLAG_SET.captures_iter(&body_sq).any(|c| {
                    let flag = c.get(1).unwrap().as_str();
                    body.lines().any(|l| {
                        let t = l.trim_start();
                        (t.starts_with("if") || t.starts_with("while")) && contains_ident(t, flag)
                    })
                }) { continue; }
                issues.push(iss(i + 1, format!("ExecuteHamB({}) inside \"{}\", which is itself the {} hook - it re-fires this same callback forever (run time error 3: stack error); use ExecuteHam() (no hooks), SetHamParam* to change arguments, or Disable/EnableHamForward around the call", ham, func, ham), "ham_recursion", false));
            }
        }
    }

    // Same re-entry class, different trigger: user_kill()/dllfunc(DLLFunc_ClientKill) inside a
    // Ham_Killed hook. The kill runs the death path again, which fires Ham_Killed again.
    if config.enabled("kill_in_killed_hook") {
        for caps in RE_REGISTERHAM_ANY.captures_iter(raw_clean) {
            if caps.get(1).unwrap().as_str() != "Ham_Killed" { continue; }
            let cb = caps.get(2).unwrap().as_str();
            let body = find_function_body_in(lines, cb);
            if body.is_empty() { continue; }
            let body_sq = squash(&body);
            if body_sq.contains("user_kill(") || body_sq.contains("DLLFunc_ClientKill") {
                let lineno = raw_clean[..caps.get(0).unwrap().start()].matches('\n').count() + 1;
                issues.push(iss(lineno, format!("the Ham_Killed callback \"{}\" kills a player again (user_kill/DLLFunc_ClientKill) - the death path re-enters this same hook (run time error 3: stack error); set health/flags instead, or defer the kill with set_task", cb), "kill_in_killed_hook", false));
            }
        }
    }

    // amxxpc warning 234 ("recursive function") on an AMX with a 4096-cell stack: each level
    // costs the frame plus every local, so a data-driven depth blows it (run time error 3).
    if config.enabled("self_recursion") {
        let mut depth = 0i32;
        let mut current: Option<(String, usize)> = None;
        for (i, (san, _)) in sanitized.iter().enumerate() {
            let before = depth;
            depth += san.matches('{').count() as i32 - san.matches('}').count() as i32;
            if before == 0 && depth > 0 {
                // the header is this line, or the last non-empty line above it (brace on its own)
                let header = if RE_FUNC_HEADER.is_match(san) { Some(san.as_str()) } else {
                    sanitized[..i].iter().rev().map(|(s, _)| s.as_str())
                        .find(|s| !s.trim().is_empty())
                };
                current = header
                    .filter(|h| !RE_STMT_KEYWORD.is_match(h))
                    .and_then(|h| RE_FUNC_HEADER.captures(h))
                    .map(|c| (c.get(1).unwrap().as_str().to_string(), i + 1));
                continue;
            }
            if before >= 1 && let Some((name, _)) = &current
                && contains_call(san, name) {
                issues.push(iss(i + 1, format!("\"{}\" calls itself (warning 234) - the AMX stack is 4096 cells and every level costs a frame plus its locals, so a data-driven depth ends in run time error 3 (stack error); rewrite as a loop", name), "self_recursion", false));
                current = None;
            }
            if before > 0 && depth == 0 { current = None; }
        }
    }

    // amxxpc warning 209: one exit returns a value and another returns nothing. The bare
    // return yields 0 - PLUGIN_CONTINUE for a command/forward, and for a Ham or fakemeta hook
    // a value outside the documented enum entirely (HAM_IGNORED and FMRES_IGNORED are both 1).
    // Only leading `return` statements count; a braceless `if (...) return` guard is left to
    // amxxpc itself, or every AMXX callback in existence would be flagged.
    if config.enabled("mixed_return") {
        let mut depth = 0i32;
        let mut start: Option<usize> = None;
        let (mut value_return, mut bare_return) = (None::<usize>, None::<usize>);
        for (i, (san, _)) in sanitized.iter().enumerate() {
            let before = depth;
            depth += san.matches('{').count() as i32 - san.matches('}').count() as i32;
            if before == 0 && depth > 0 {
                start = Some(i);
                value_return = None;
                bare_return = None;
            }
            if start.is_some() && before >= 1 {
                let t = san.trim();
                if let Some(rest) = t.strip_prefix("return") {
                    let rest = rest.trim_start_matches(|c: char| c.is_whitespace());
                    if rest.is_empty() || rest.starts_with(';') { bare_return.get_or_insert(i + 1); }
                    else { value_return.get_or_insert(i + 1); }
                }
            }
            if before > 0 && depth == 0 {
                if let (Some(vl), Some(bl)) = (value_return, bare_return) {
                    issues.push(iss(bl, format!("this function returns a value on line {} but nothing here (warning 209) - the bare return hands the caller 0: PLUGIN_CONTINUE for a command/forward, and a value outside the enum for a Ham/fakemeta hook (HAM_IGNORED and FMRES_IGNORED are 1); return a value on every path", vl), "mixed_return", false));
                }
                start = None;
            }
        }
    }

    // A task keyed by an ENTITY fires later, by which point the entity may be long gone -
    // remove_entity, a round restart or another plugin's cleanup all free the edict. Touching
    // its fields then raises "[FAKEMETA] Invalid entity" (run time error 10). Player-keyed
    // tasks are out of scope here (other rules cover the player-validity side).
    if config.enabled("task_entity_not_validated") {
        let validators = validator_functions(&sanitized);
        for caps in RE_SET_TASK_CB.captures_iter(raw_clean) {
            let cb = caps.get(1).unwrap().as_str();
            let taskid = caps.get(2).unwrap().as_str();
            if !RE_ENTITY_NAME.is_match(taskid) { continue; }
            let body = find_function_body_in(lines, cb);
            if body.is_empty() { continue; }
            if !RE_ENTITY_FIELD_ACCESS.is_match(&body) || RE_ENTITY_VALIDITY_GUARD.is_match(&body) { continue; }
            // guarded through a local wrapper (`if (!Valid(ent)) return`)
            if validators.iter().any(|v| contains_call(&body, v)) { continue; }
            let lineno = raw_clean[..caps.get(0).unwrap().start()].matches('\n').count() + 1;
            issues.push(iss(lineno, format!("the task callback \"{}\" reads/writes entity fields but never checks pev_valid() - '{}' can be freed before the task fires (remove_entity, round restart, another plugin), and the delayed call then hits \"[FAKEMETA] Invalid entity\" (run time error 10)", cb, taskid), "task_entity_not_validated", false));
        }
    }

    // amxconst.inc: PLUGIN_HANDLED in a say/say_team handler blocks the message for everyone,
    // including the other plugins' say hooks. Unconditionally, it eats all server chat.
    if config.enabled("say_hook_handled") {
        for caps in RE_SAY_CLCMD.captures_iter(raw_clean) {
            let cb = caps.get(1).unwrap().as_str();
            let body = find_function_body_in(lines, cb);
            if body.is_empty() || !returns_unconditionally(&body, "PLUGIN_HANDLED") { continue; }
            let lineno = raw_clean[..caps.get(0).unwrap().start()].matches('\n').count() + 1;
            issues.push(iss(lineno, format!("the say handler \"{}\" returns PLUGIN_HANDLED on every call - the message never reaches chat and no other plugin's say hook runs; return PLUGIN_CONTINUE unless this call really consumed the message", cb), "say_hook_handled", false));
        }
    }

    // Same re-entry class on the message path: message_begin() from inside the handler of that
    // very message id re-enters the hook. emessage_begin() exists precisely for this - it sends
    // the message without re-triggering AMXX message hooks.
    if config.enabled("message_recursion") {
        let hooks: Vec<(String, String)> = RE_REGISTER_MESSAGE_ID.captures_iter(raw_clean)
            .map(|c| (squash(c.get(1).unwrap().as_str()), c.get(2).unwrap().as_str().to_string()))
            .collect();
        if !hooks.is_empty() {
            for (i, line) in lines.iter().enumerate() {
                let Some(caps) = RE_MESSAGE_BEGIN_ID.captures(line) else { continue };
                let msg = squash(caps.get(1).unwrap().as_str());
                let Some(func) = enclosing_function_name(lines, i, &function_names) else { continue };
                if !hooks.iter().any(|(m, cb)| *m == msg && *cb == func) { continue; }
                issues.push(iss(i + 1, format!("message_begin({}) inside \"{}\", the registered handler for that same message - every send re-enters this hook (run time error 3: stack error / server crash); use emessage_begin(), which does not re-trigger message hooks", caps.get(1).unwrap().as_str().trim(), func), "message_recursion", false));
            }
        }
    }

    // zp50_core blocks the infection when zp_fw_core_infect_pre returns PLUGIN_HANDLED. Doing
    // that on every call means the first zombie of the round can never be picked, and the mode
    // never starts (the server sits in an endless "choosing zombie" loop).
    if config.enabled("zp_infect_pre_handled") {
        for name in ["zp_fw_core_infect_pre", "zp_fw_core_cure_pre"] {
            let body = find_function_body_in(lines, name);
            if body.is_empty() || !returns_unconditionally(&body, "PLUGIN_HANDLED") { continue; }
            let lineno = raw_clean.find(&format!("public {}", name))
                .map(|p| raw_clean[..p].matches('\n').count() + 1).unwrap_or(1);
            issues.push(iss(lineno, format!("{} returns PLUGIN_HANDLED unconditionally - it blocks EVERY infection/cure, including the round's first zombie, so the game mode never starts; block only the cases you mean to", name), "zp_infect_pre_handled", false));
        }
    }

    if config.enabled("set_ham_param_mismatch") {
        // SetHamParamFloat/Integer(which, ..) picks the setter by hand instead of by tag -
        // "which" is the 1-indexed position in the Ham_* forward's own declared parameter
        // list (e.g. Ham_TakeDamage's function(this, idinflictor, idattacker, Float:damage,
        // damagebits) makes SetHamParamFloat(4, ..) correct and SetHamParamInteger(4, ..)
        // wrong), and nothing enforces that the setter family matches the slot's real type.
        for caps in RE_REGISTERHAM_ANY.captures_iter(raw_clean) {
            let ham = caps.get(1).unwrap().as_str();
            let cb = caps.get(2).unwrap().as_str();
            let Some((_, types)) = HAM_WHICH_PARAM_TYPES.iter().find(|(name, _)| *name == ham) else { continue };
            let body = find_function_body_in(lines, cb);
            if body.is_empty() { continue; }
            let cb_start = lines.iter().position(|ln| is_public_def_line(ln, cb));
            for pcaps in RE_SET_HAM_PARAM.captures_iter(&body) {
                let setter_family = if &pcaps[1] == "Float" { EfType::F } else { EfType::I };
                let Ok(which) = pcaps[2].parse::<usize>() else { continue };
                let Some(expected) = which.checked_sub(1).and_then(|i| types.get(i)) else { continue };
                if *expected != setter_family {
                    let lineno = cb_start.map(|s| s + 1 + body[..pcaps.get(0).unwrap().start()].matches('\n').count()).unwrap_or(0);
                    issues.push(iss(lineno, format!(
                        "SetHamParam{}({}, ..) in \"{}\" targets {}'s parameter #{}, which is {} - use SetHamParam{}() instead",
                        &pcaps[1], which, cb, ham, which,
                        if *expected == EfType::F { "Float" } else { "int/entity" },
                        if *expected == EfType::F { "Float" } else { "Integer" }
                    ), "set_ham_param_mismatch", false));
                }
            }
        }
    }

    if config.enabled("zp43_mixing") && raw_clean.contains("#include <zombieplague>")
        && (raw_clean.contains("#include <zp50_") || RE_ZP43_NATIVE.is_match(raw_clean).eq(&false))
        && raw_clean.contains("#include <zp50_") {
            let pos = raw_clean.find("#include <zombieplague>").unwrap();
            let lineno = raw_clean[..pos].matches('\n').count() + 1;
            issues.push(iss(lineno, "mixing ZP 4.3 API (<zombieplague>) with zp50 includes fails to load without the compat addon ('missing natives')".into(), "zp43_mixing", false));
        }
    if config.enabled("zp43_mixing") && raw_clean.contains("#include <zp50_")
        && let Some(m) = RE_ZP43_NATIVE.find(raw_clean) {
        let lineno = raw_clean[..m.start()].matches('\n').count() + 1;
        issues.push(iss(lineno, "legacy ZP 4.3 native used alongside zp50 includes - only works with the 4.3 compat addon loaded".into(), "zp43_mixing", false));
    }
}

#[cfg(test)]
mod tests {
    use crate::config::RulesConfig;
    use crate::engine::lint_file;

    fn lint_str(name: &str, content: &str) -> Vec<&'static str> {
        let path = std::env::temp_dir().join(format!("zplint_det_{}_{}.sma", name, std::process::id()));
        std::fs::write(&path, content).unwrap();
        let issues = lint_file(&path, &RulesConfig::default());
        std::fs::remove_file(path).unwrap();
        issues.into_iter().map(|i| i.rule_id).collect()
    }

    #[test]
    fn else_paren_flagged() {
        let r = lint_str("elsep", "public f(item) {\n\tif (item == 0) { a(); }\n\telse (item == 1) { b(); }\n}\n");
        assert!(r.contains(&"else_paren"));
        let ok = lint_str("elseok", "public f(item) {\n\tif (item == 0) { a(); }\n\telse if (item == 1) { b(); }\n}\n");
        assert!(!ok.contains(&"else_paren"));
    }

    #[test]
    fn string_compare_flagged() {
        let r = lint_str("strcmp1", "public f() {\n\tnew name[32];\n\tif (name == \"admin\") return 1;\n\treturn 0;\n}\n");
        assert!(r.contains(&"string_literal_compare"));
        let ok = lint_str("strcmp2", "public f() {\n\tnew name[32];\n\tif (equal(name, \"admin\")) return 1;\n\treturn 0;\n}\n");
        assert!(!ok.contains(&"string_literal_compare"));
        // == "..." inside a string literal must not fire
        let ok2 = lint_str("strcmp3", "public f(id) {\n\tclient_print(id, print_chat, \"x == \\\"y\\\"\");\n}\n");
        assert!(!ok2.contains(&"string_literal_compare"));
    }

    #[test]
    fn set_task_int_interval() {
        let r = lint_str("taskint", "public plugin_init() {\n\tset_task(10, \"tick\");\n}\npublic tick() {}\n");
        assert!(r.contains(&"set_task_int_interval"));
        let ok = lint_str("taskfloat", "public plugin_init() {\n\tset_task(10.0, \"tick\");\n}\npublic tick() {}\n");
        assert!(!ok.contains(&"set_task_int_interval"));
    }

    #[test]
    fn pev_float_int() {
        let r = lint_str("pevint", "public f(id) {\n\tset_pev(id, pev_health, 100)\n}\n");
        assert!(r.contains(&"pev_float_int"));
        let ok = lint_str("pevfloat", "public f(id) {\n\tset_pev(id, pev_health, 100.0)\n}\n");
        assert!(!ok.contains(&"pev_float_int"));
    }

    #[test]
    fn int_native_float() {
        let r = lint_str("intfl", "public f(id) {\n\tset_user_health(id, 100.0)\n}\n");
        assert!(r.contains(&"int_native_float"));
        let ok = lint_str("intok", "public f(id) {\n\tset_user_health(id, 100)\n}\n");
        assert!(!ok.contains(&"int_native_float"));
    }

    #[test]
    fn engfunc_int_float() {
        let r = lint_str("engf1", "public f(id) {\n\tengfunc(EngFunc_WriteByte, 1.0)\n}\n");
        assert!(r.contains(&"engfunc_int_float"));
        let r2 = lint_str("engf2", "public f(id, Float:origin[3], Float:dist) {\n\tengfunc(EngFunc_WalkMove, id, origin, dist, 1.0)\n}\n");
        assert!(r2.contains(&"engfunc_int_float"));
        let ok = lint_str("engfok", "public f(id) {\n\tengfunc(EngFunc_WriteByte, 1)\n}\n");
        assert!(!ok.contains(&"engfunc_int_float"));
        let ok2 = lint_str("engfok2", "public f(id, Float:origin[3], Float:dist) {\n\tengfunc(EngFunc_WalkMove, id, origin, dist, WALKMOVE_NORMAL)\n}\n");
        assert!(!ok2.contains(&"engfunc_int_float"));
    }

    #[test]
    fn engfunc_float_int() {
        // int literal into a Float parameter -> flagged
        let r = lint_str("engfi1", "public f(id) {\n\tengfunc(EngFunc_SetClientMaxspeed, id, 300)\n}\n");
        assert!(r.contains(&"engfunc_float_int"));
        // 12-arg PlaybackEvent: fparam1 (Float, position 7) as a bare int literal -> flagged
        let r2 = lint_str("engfi2", "public f() {\n\tnew Float:o[3]; new Float:a[3];\n\tengfunc(EngFunc_PlaybackEvent, 0, 0, 0, 0.1, o, a, 5, 0.0, 0, 0, 0, 0)\n}\n");
        assert!(r2.contains(&"engfunc_float_int"));
        // correctly typed -> not flagged
        let ok = lint_str("engfiok", "public f(id) {\n\tengfunc(EngFunc_SetClientMaxspeed, id, 300.0)\n}\n");
        assert!(!ok.contains(&"engfunc_float_int"));
        // bare int literal 0 is bit-identical to 0.0 - exempt
        let ok2 = lint_str("engfiok2", "public f(id) {\n\tengfunc(EngFunc_SetClientMaxspeed, id, 0)\n}\n");
        assert!(!ok2.contains(&"engfunc_float_int"));
    }

    #[test]
    fn entity_ev_type_mismatch() {
        // EV_FL_ (Float family) field passed to the int native -> flagged
        let r = lint_str("evmis1", "public f(id) {\n\tentity_set_int(id, EV_FL_gravity, 2)\n}\n");
        assert!(r.contains(&"entity_ev_type_mismatch"));
        // EV_INT_ field passed to the float native -> flagged
        let r2 = lint_str("evmis2", "public f(id) {\n\tentity_set_float(id, EV_INT_effects, 1.0)\n}\n");
        assert!(r2.contains(&"entity_ev_type_mismatch"));
        // EV_VEC_ field passed to entity_get_int -> flagged
        let r3 = lint_str("evmis3", "public f(id) {\n\tnew x = entity_get_int(id, EV_VEC_origin)\n}\n");
        assert!(r3.contains(&"entity_ev_type_mismatch"));
        // correctly matched family -> not flagged
        let ok = lint_str("evok", "public f(id) {\n\tentity_set_float(id, EV_FL_gravity, 2.0)\n\tentity_set_int(id, EV_INT_effects, 1)\n}\n");
        assert!(!ok.contains(&"entity_ev_type_mismatch"));
    }

    #[test]
    fn ham_param_mismatch() {
        // int literal into Ham_TakeDamage's Float damage slot -> flagged
        let r = lint_str("ham1", "public f(victim, id) {\n\tExecuteHamB(Ham_TakeDamage, victim, id, id, 25, DMG_ACID)\n}\n");
        assert!(r.contains(&"ham_float_int"));
        // float literal into Ham_Use's int use_type slot -> flagged
        let r2 = lint_str("ham2", "public f(ent, a, b) {\n\tExecuteHam(Ham_Use, ent, a, b, 1.0, 300.0)\n}\n");
        assert!(r2.contains(&"ham_int_float"));
        // correctly typed -> not flagged
        let ok = lint_str("hamok", "public f(victim, id) {\n\tExecuteHamB(Ham_TakeDamage, victim, id, id, 25.0, DMG_ACID)\n}\n");
        assert!(!ok.contains(&"ham_float_int"));
        assert!(!ok.contains(&"ham_int_float"));
        // a variable/constant argument can't be statically checked - must not flag
        let ok2 = lint_str("hamokvar", "public f(victim, id, Float:dmg) {\n\tExecuteHamB(Ham_TakeDamage, victim, id, id, dmg, DMG_ACID)\n}\n");
        assert!(!ok2.contains(&"ham_float_int"));
        assert!(!ok2.contains(&"ham_int_float"));
    }

    #[test]
    fn cs_float_int_rule() {
        let r = lint_str("csfi1", "public f(id) {\n\tcs_set_c4_explode_time(id, 10)\n}\n");
        assert!(r.contains(&"cs_float_int"));
        let r2 = lint_str("csfi2", "public f(id) {\n\tcs_set_user_lastactivity(id, 5)\n}\n");
        assert!(r2.contains(&"cs_float_int"));
        let ok = lint_str("csfiok", "public f(id) {\n\tcs_set_c4_explode_time(id, 10.0)\n}\n");
        assert!(!ok.contains(&"cs_float_int"));
        // bare 0 is bit-identical to 0.0 - exempt
        let ok2 = lint_str("csfiok2", "public f(id) {\n\tcs_set_c4_explode_time(id, 0)\n}\n");
        assert!(!ok2.contains(&"cs_float_int"));
    }

    #[test]
    fn fun_float_int_rule() {
        let r = lint_str("funfi1", "public f(id) {\n\tset_user_gravity(id, 1)\n}\n");
        assert!(r.contains(&"fun_float_int"));
        let r2 = lint_str("funfi2", "public f(id) {\n\tset_user_maxspeed(id, 250)\n}\n");
        assert!(r2.contains(&"fun_float_int"));
        let ok = lint_str("funfiok", "public f(id) {\n\tset_user_gravity(id, 1.0)\n\tset_user_maxspeed(id, 250.0)\n}\n");
        assert!(!ok.contains(&"fun_float_int"));
        let ok2 = lint_str("funfiok2", "public f(id) {\n\tset_user_gravity(id, 0)\n}\n");
        assert!(!ok2.contains(&"fun_float_int"));
    }

    #[test]
    fn amxmodx_param_mismatch() {
        // fxtime (param #7) is Float - bare int literal is wrong
        let r = lint_str("amx1", "public f(id) {\n\tset_hudmessage(255, 0, 0, -1.0, 0.35, 0, 6, 12.0, 0.1, 0.2)\n}\n");
        assert!(r.contains(&"amxmodx_float_int"));
        // x (param #4) is Float - float literal is correct, but flip channel(int, #6) to a float -> wrong
        let r2 = lint_str("amx2", "public f(id) {\n\temit_sound(id, 1, \"sound.wav\", 1.0, 0.8, 1.5, 100)\n}\n");
        assert!(r2.contains(&"amxmodx_int_float"));
        // change_task's newTime (param #2) is Float
        let r3 = lint_str("amx3", "public f() {\n\tchange_task(1, 5, 0)\n}\n");
        assert!(r3.contains(&"amxmodx_float_int"));
        // all correctly typed -> not flagged
        let ok = lint_str("amxok", "public f(id) {\n\tset_hudmessage(255, 0, 0, -1.0, 0.35, 0, 6.0, 12.0, 0.1, 0.2)\n\temit_sound(id, 1, \"sound.wav\", 1.0, 0.8, 0, 100)\n\tchange_task(1, 5.0, 0)\n}\n");
        assert!(!ok.contains(&"amxmodx_float_int"));
        assert!(!ok.contains(&"amxmodx_int_float"));
    }

    #[test]
    fn userid_index() {
        let r = lint_str("userid", "new g_x[33];\npublic f(id) {\n\tg_x[get_user_userid(id)]++;\n}\n");
        assert!(r.contains(&"userid_as_index"));
    }

    #[test]
    fn find_ent_no_advance() {
        let r = lint_str("fent", "public f() {\n\tnew ent;\n\twhile ((ent = find_ent_by_class(-1, \"x\"))) {\n\t\tremove_entity(ent);\n\t}\n}\n");
        assert!(r.contains(&"find_ent_no_advance"));
        let ok = lint_str("fentok", "public f() {\n\tnew ent = -1;\n\twhile ((ent = find_ent_by_class(ent, \"x\")) > 0) {\n\t\tremove_entity(ent);\n\t}\n}\n");
        assert!(!ok.contains(&"find_ent_no_advance"));
    }

    #[test]
    fn precache_mp3_and_prefix() {
        let r = lint_str("mp3", "public plugin_precache() {\n\tprecache_sound(\"music/theme.mp3\")\n}\n");
        assert!(r.contains(&"precache_mp3"));
        let r2 = lint_str("sndpre", "public plugin_precache() {\n\tprecache_sound(\"sound/zombie/pain.wav\")\n}\n");
        assert!(r2.contains(&"sound_prefix"));
        let ok = lint_str("sndok", "public plugin_precache() {\n\tprecache_sound(\"zombie/pain.wav\")\n}\n");
        assert!(!ok.contains(&"sound_prefix") && !ok.contains(&"precache_mp3"));
    }

    #[test]
    fn te_reliable() {
        let r = lint_str("terel", "public f(id) {\n\tmessage_begin(MSG_ONE, SVC_TEMPENTITY, {0,0,0}, id)\n\tmessage_end()\n}\n");
        assert!(r.contains(&"te_reliable"));
        let ok = lint_str("terelok", "public f() {\n\tmessage_begin(MSG_BROADCAST, SVC_TEMPENTITY)\n\tmessage_end()\n}\n");
        assert!(!ok.contains(&"te_reliable"));
    }

    #[test]
    fn assignment_in_condition_rule() {
        let r = lint_str("asgn", "public f(x) {\n\tif (x = 1) return 1;\n\treturn 0;\n}\n");
        assert!(r.contains(&"assignment_in_condition"));
        let ok = lint_str("asgnok", "public f(x) {\n\tif (x == 1) return 1;\n\tif ((x = other())) return 2;\n\treturn 0;\n}\n");
        assert!(!ok.contains(&"assignment_in_condition"));
        let ok2 = lint_str("asgnok2", "public f(x) {\n\tif (x >= 1) return 1;\n\treturn 0;\n}\n");
        assert!(!ok2.contains(&"assignment_in_condition"));
    }

    #[test]
    fn self_assignment_rule() {
        let r = lint_str("selfa", "public f(id) {\n\tg_class[id] = g_class[id];\n}\n");
        assert!(r.contains(&"self_assignment"));
        let ok = lint_str("selfok", "public f(id) {\n\tg_class[id] = g_next[id];\n}\n");
        assert!(!ok.contains(&"self_assignment"));
    }

    #[test]
    fn comparison_as_statement_rule() {
        let r = lint_str("cmpst", "public f() {\n\tg_mode == 5;\n}\n");
        assert!(r.contains(&"comparison_as_statement"));
        let ok = lint_str("cmpok", "public f() {\n\tif (g_mode == 5) return;\n}\n");
        assert!(!ok.contains(&"comparison_as_statement"));
    }

    #[test]
    fn infect_lasthuman_survivor_rule() {
        // Infection-by-damage handler with neither guard -> flagged
        let bad = lint_str("infbad", "public fw_TakeDamage(victim, inflictor, attacker, Float:damage, dtype) {\n\tif (zp_core_is_zombie(attacker) && !zp_core_is_zombie(victim))\n\t\tzp_core_infect(victim, attacker);\n}\n");
        assert!(bad.contains(&"zp_infect_lasthuman_survivor"));
        // Both guards present -> not flagged
        let ok = lint_str("infok", "public fw_TakeDamage(victim, inflictor, attacker, Float:damage, dtype) {\n\tif (zp_class_survivor_get(victim)) return HAM_IGNORED;\n\tif (zp_core_get_human_count() == 1) return HAM_IGNORED;\n\tzp_core_infect(victim, attacker);\n}\n");
        assert!(!ok.contains(&"zp_infect_lasthuman_survivor"));
        // Handler that does not infect -> not flagged
        let noinf = lint_str("infnone", "public fw_TakeDamage(victim, inflictor, attacker, Float:damage, dtype) {\n\tif (!is_user_alive(attacker)) return HAM_IGNORED;\n\treturn HAM_IGNORED;\n}\n");
        assert!(!noinf.contains(&"zp_infect_lasthuman_survivor"));
    }

    #[test]
    fn contain_and_strcmp_truthy() {
        let r = lint_str("cont", "public f() {\n\tnew msg[64];\n\tif (contain(msg, \"admin\")) return 1;\n\treturn 0;\n}\n");
        assert!(r.contains(&"contain_truthy"));
        let ok = lint_str("contok", "public f() {\n\tnew msg[64];\n\tif (contain(msg, \"admin\") != -1) return 1;\n\treturn 0;\n}\n");
        assert!(!ok.contains(&"contain_truthy"));
        let r2 = lint_str("strc", "public f() {\n\tnew a[8], b[8];\n\tif (strcmp(a, b)) return 1;\n\treturn 0;\n}\n");
        assert!(r2.contains(&"strcmp_truthy"));
        let ok2 = lint_str("strcok", "public f() {\n\tnew a[8], b[8];\n\tif (strcmp(a, b) == 0) return 1;\n\treturn 0;\n}\n");
        assert!(!ok2.contains(&"strcmp_truthy"));
    }

    #[test]
    fn sql_fieldname_truthy_rule() {
        let r = lint_str("sqlfn", "public f(query) {\n\tif (SQL_FieldNameToNum(query, \"id\")) return 1;\n\treturn 0;\n}\n");
        assert!(r.contains(&"sql_fieldname_truthy"));
        let ok = lint_str("sqlfnok", "public f(query) {\n\tif (SQL_FieldNameToNum(query, \"id\") != -1) return 1;\n\treturn 0;\n}\n");
        assert!(!ok.contains(&"sql_fieldname_truthy"));
        // assigning to a variable first (the common real-world idiom) is not a bare-truthy use
        let ok2 = lint_str("sqlfnvar", "public f(query) {\n\tnew col = SQL_FieldNameToNum(query, \"id\");\n\treturn col;\n}\n");
        assert!(!ok2.contains(&"sql_fieldname_truthy"));
    }

    #[test]
    fn func_id_truthy_rule() {
        // direct bare call in the condition
        let r = lint_str("fid1", "public f(name[]) {\n\tif (get_xvar_id(name)) return 1;\n\treturn 0;\n}\n");
        assert!(r.contains(&"func_id_truthy"));
        // real-world idiom: assign to a variable, then test it bare a couple lines later
        // (regression case from meus_plugins_organizados/plmenu.sma)
        let r2 = lint_str("fid2", "public f(name[]) {\n\tnew x = get_xvar_id(name);\n\tif (x) {\n\t\treturn 1;\n\t}\n\treturn 0;\n}\n");
        assert!(r2.contains(&"func_id_truthy"));
        // get_func_id, negated bare check
        let r3 = lint_str("fid3", "public f(cb[]) {\n\tnew fid = get_func_id(cb);\n\tif (!fid) return 0;\n\treturn 1;\n}\n");
        assert!(r3.contains(&"func_id_truthy"));
        // correctly compared with != -1 -> not flagged
        let ok = lint_str("fidok", "public f(name[]) {\n\tnew x = get_xvar_id(name);\n\tif (x != -1) {\n\t\treturn 1;\n\t}\n\treturn 0;\n}\n");
        assert!(!ok.contains(&"func_id_truthy"));
        let ok2 = lint_str("fidok2", "public f(name[]) {\n\tif (get_xvar_id(name) != -1) return 1;\n\treturn 0;\n}\n");
        assert!(!ok2.contains(&"func_id_truthy"));
    }

    #[test]
    fn zp_id_get_truthy_rule() {
        let r = lint_str("zid1", "public f(name[]) {\n\tif (zp_items_get_id(name)) return 1;\n\treturn 0;\n}\n");
        assert!(r.contains(&"zp_id_get_truthy"));
        let r2 = lint_str("zid2", "public f(name[]) {\n\tnew id = zp_class_zombie_get_id(name);\n\tif (id) {\n\t\treturn 1;\n\t}\n\treturn 0;\n}\n");
        assert!(r2.contains(&"zp_id_get_truthy"));
        let ok = lint_str("zidok", "public f(name[]) {\n\tnew id = zp_gamemodes_get_id(name);\n\tif (id != -1) {\n\t\treturn 1;\n\t}\n\treturn 0;\n}\n");
        assert!(!ok.contains(&"zp_id_get_truthy"));
    }

    #[test]
    fn formatex_self_rule() {
        let r = lint_str("fmx", "public f() {\n\tnew buf[64];\n\tformatex(buf, charsmax(buf), \"prefix %s\", buf);\n}\n");
        assert!(r.contains(&"formatex_self"));
        let ok = lint_str("fmxok", "public f() {\n\tnew buf[64], src[64];\n\tformatex(buf, charsmax(buf), \"prefix %s\", src);\n}\n");
        assert!(!ok.contains(&"formatex_self"));
    }

    #[test]
    fn unbalanced_preprocessor_rule() {
        let r = lint_str("ppbad", "#if defined X\nnew g_a;\npublic plugin_init() {\n}\n");
        assert!(r.contains(&"unbalanced_preprocessor"));
        let ok = lint_str("ppok", "#if defined X\nnew g_a;\n#endif\npublic plugin_init() {\n}\n");
        assert!(!ok.contains(&"unbalanced_preprocessor"));
    }

    #[test]
    fn unbalanced_braces_rule() {
        let r = lint_str("brbad", "public plugin_init() {\n\tregister_plugin(\"x\", \"1\", \"a\");\n\npublic other() {\n}\n");
        assert!(r.contains(&"unbalanced_braces"));
        let ok = lint_str("brok", "public plugin_init() {\n\tregister_plugin(\"x\", \"1\", \"a\");\n}\n");
        assert!(!ok.contains(&"unbalanced_braces"));
        // braces inside strings/chars must not count
        let ok2 = lint_str("brstr", "public f() {\n\tnew c = '{';\n\tclient_print(0, print_chat, \"{ %d }\", c);\n}\n");
        assert!(!ok2.contains(&"unbalanced_braces"));
    }

    #[test]
    fn unterminated_string_rule() {
        let r = lint_str("unterm", "public f(id) {\n\tclient_print(id, print_chat, \"Welcome!);\n}\n");
        assert!(r.contains(&"unterminated_string"));
        let ok = lint_str("untermok", "public f(id) {\n\tclient_print(id, print_chat, \"Welcome ^\"quoted^\"!\");\n}\n");
        assert!(!ok.contains(&"unterminated_string"));
    }

    #[test]
    fn player_array_32_rule() {
        let r = lint_str("p32", "new g_hp[32];\npublic f(id) {\n\tg_hp[id] = 100;\n}\n");
        assert!(r.contains(&"player_array_32"));
        let ok = lint_str("p33", "new g_hp[33];\npublic f(id) {\n\tg_hp[id] = 100;\n}\n");
        assert!(!ok.contains(&"player_array_32"));
        let ok2 = lint_str("p32i", "new g_slots[32];\npublic f() {\n\tfor (new i = 0; i < 32; i++) g_slots[i] = 0;\n}\n");
        assert!(!ok2.contains(&"player_array_32"));
    }

    #[test]
    fn forward_arity_rule() {
        let r = lint_str("arity", "public plugin_init(id) {\n}\n");
        assert!(r.contains(&"forward_arity"));
        let r2 = lint_str("arity2", "public client_putinserver(id, extra) {\n}\n");
        assert!(r2.contains(&"forward_arity"));
        let ok = lint_str("arityok", "public plugin_init() {\n}\npublic client_putinserver(id) {\n}\n");
        assert!(!ok.contains(&"forward_arity"));
    }

    #[test]
    fn stacked_case_rule() {
        let r = lint_str("scase", "public f(w) {\n\tswitch (w) {\n\t\tcase 1:\n\t\tcase 2: g();\n\t}\n}\n");
        assert!(r.contains(&"stacked_case"));
        let ok = lint_str("scaseok", "public f(w) {\n\tswitch (w) {\n\t\tcase 1, 2: g();\n\t}\n}\n");
        assert!(!ok.contains(&"stacked_case"));
    }

    #[test]
    fn global_shadowing_rule() {
        let r = lint_str("shadow", "new g_count;\npublic f() {\n\tnew g_count = 1;\n\tg_count++;\n}\n");
        assert!(r.contains(&"global_shadowing"));
        let ok = lint_str("shadowok", "new g_count;\npublic f() {\n\tnew local = 1;\n\tg_count += local;\n}\n");
        assert!(!ok.contains(&"global_shadowing"));
    }

    #[test]
    fn loops_context_rules() {
        let r = lint_str("bufloop", "public f() {\n\tfor (new i = 0; i < 32; i++) {\n\t\tnew name[64];\n\t\tget_user_name(i, name, charsmax(name));\n\t}\n}\n");
        assert!(r.contains(&"buffer_in_loop"));
        let r2 = lint_str("rfloop", "public f() {\n\tnew buf[128], len;\n\tfor (new i = 0; i < 10; i++) {\n\t\tread_file(\"x.txt\", i, buf, charsmax(buf), len);\n\t}\n}\n");
        assert!(r2.contains(&"read_file_loop"));
        let ok = lint_str("bufok", "public f() {\n\tnew name[64];\n\tfor (new i = 0; i < 32; i++) {\n\t\tget_user_name(i, name, charsmax(name));\n\t}\n}\n");
        assert!(!ok.contains(&"buffer_in_loop"));
    }

    #[test]
    fn get_cvar_hotpath_rule() {
        let r = lint_str("cvarhot", "public plugin_init() {\n\tregister_event(\"DeathMsg\", \"ev_death\", \"a\");\n}\npublic ev_death() {\n\tif (get_cvar_num(\"zp_on\")) return;\n}\n");
        assert!(r.contains(&"get_cvar_hotpath"));
        let ok = lint_str("cvarok", "public plugin_init() {\n\tnew v = get_cvar_num(\"zp_on\");\n}\n");
        assert!(!ok.contains(&"get_cvar_hotpath"));
    }

    #[test]
    fn deathmsg_killer_rule() {
        let r = lint_str("dmsg", "new g_kills[33];\npublic plugin_init() {\n\tregister_event(\"DeathMsg\", \"ev_death\", \"a\");\n}\npublic ev_death() {\n\tnew killer = read_data(1);\n\tg_kills[killer]++;\n}\n");
        assert!(r.contains(&"deathmsg_killer_guard"));
        let ok = lint_str("dmsgok", "new g_kills[33];\npublic plugin_init() {\n\tregister_event(\"DeathMsg\", \"ev_death\", \"a\");\n}\npublic ev_death() {\n\tnew killer = read_data(1);\n\tif (!is_user_connected(killer)) return;\n\tg_kills[killer]++;\n}\n");
        assert!(!ok.contains(&"deathmsg_killer_guard"));
    }

    #[test]
    fn zp50_rules() {
        let r = lint_str("zpreg", "public plugin_precache() {\n\tzp_items_register(\"Trip Mine\", 20);\n}\n");
        assert!(r.contains(&"zp50_register_return"));
        let ok = lint_str("zpregok", "new g_item;\npublic plugin_precache() {\n\tg_item = zp_items_register(\"Trip Mine\", 20);\n}\n");
        assert!(!ok.contains(&"zp50_register_return"));

        let r2 = lint_str("zpatt", "public zp_fw_core_infect(id, attacker) {\n\tzp_ammopacks_set(attacker, zp_ammopacks_get(attacker) + 5);\n}\n");
        assert!(r2.contains(&"zp_fw_attacker_guard"));
        let ok2 = lint_str("zpattok", "public zp_fw_core_infect(id, attacker) {\n\tif (!attacker || !is_user_connected(attacker)) return;\n\tzp_ammopacks_set(attacker, zp_ammopacks_get(attacker) + 5);\n}\n");
        assert!(!ok2.contains(&"zp_fw_attacker_guard"));

        let r3 = lint_str("zpsel", "public zp_fw_items_select_pre(id, itemid, ignorecost) {\n\tif (zp_core_is_zombie(id))\n\t\treturn ZP_ITEM_DONT_SHOW;\n\treturn ZP_ITEM_AVAILABLE;\n}\n");
        assert!(r3.contains(&"zp_select_pre_filter"));
        let ok3 = lint_str("zpselok", "new g_item;\npublic zp_fw_items_select_pre(id, itemid, ignorecost) {\n\tif (itemid != g_item)\n\t\treturn ZP_ITEM_AVAILABLE;\n\tif (zp_core_is_zombie(id))\n\t\treturn ZP_ITEM_DONT_SHOW;\n\treturn ZP_ITEM_AVAILABLE;\n}\n");
        assert!(!ok3.contains(&"zp_select_pre_filter"));
    }

    #[test]
    fn unreachable_code_rule() {
        let r = lint_str("unreach", "public f(id) {\n\treturn PLUGIN_HANDLED;\n\tclient_print(id, print_chat, \"x\");\n}\n");
        assert!(r.contains(&"unreachable_code"));
        let ok = lint_str("unreachok", "public f(id) {\n\tif (id)\n\t\treturn PLUGIN_HANDLED;\n\tclient_print(id, print_chat, \"x\");\n\treturn PLUGIN_CONTINUE;\n}\n");
        assert!(!ok.contains(&"unreachable_code"));
        let ok2 = lint_str("unreach2", "public f(id) {\n\tswitch (id) {\n\t\tcase 1: return 1;\n\t\tcase 2: return 2;\n\t}\n\treturn 0;\n}\n");
        assert!(!ok2.contains(&"unreachable_code"));
    }

    #[test]
    fn read_data_bounds_check() {
        let r = lint_str(
            "rdb1",
            "public plugin_init() {\n\tregister_event(\"DeathMsg\", \"event_death\", \"a\")\n}\npublic event_death() {\n\tnew x = read_data(4)\n}\n",
        );
        assert!(r.contains(&"read_data_bounds"));
        let ok = lint_str(
            "rdb2",
            "public plugin_init() {\n\tregister_event(\"DeathMsg\", \"event_death\", \"a\")\n}\npublic event_death() {\n\tnew x = read_data(3)\n}\n",
        );
        assert!(!ok.contains(&"read_data_bounds"));
    }

    #[test]
    fn player_flag_conflicts() {
        let r = lint_str("gpf1", "public f() {\n\tnew p[32], n\n\tget_players(p, n, \"ab\")\n}\n");
        assert!(r.contains(&"get_players_flags"));
        let ok = lint_str("gpf2", "public f() {\n\tnew p[32], n\n\tget_players(p, n, \"a\")\n}\n");
        assert!(!ok.contains(&"get_players_flags"));
        let r2 = lint_str("fpf1", "public f() {\n\tfind_player(\"ka\")\n}\n");
        assert!(r2.contains(&"find_player_flags"));
        let ok2 = lint_str("fpf2", "public f() {\n\tfind_player(\"k\", 1)\n}\n");
        assert!(!ok2.contains(&"find_player_flags"));
    }

    #[test]
    fn sql_injection_rule() {
        let r = lint_str(
            "sqlinj1",
            "public f(id) {\n\tnew q[256], n[32]\n\tget_user_name(id, n, charsmax(n))\n\tformat(q, charsmax(q), \"SELECT '%s'\", n)\n\tSQL_ThreadQuery(g_t, \"h\", q)\n}\n",
        );
        assert!(r.contains(&"sql_injection"));
        let ok = lint_str(
            "sqlinj2",
            "public f(id) {\n\tnew q[256], n[32]\n\tget_user_name(id, n, charsmax(n))\n\tSQL_QuoteString(g_db, q, charsmax(q), n)\n\tSQL_ThreadQuery(g_t, \"h\", q)\n}\n",
        );
        assert!(!ok.contains(&"sql_injection"));
    }

    #[test]
    fn format_injection_rule() {
        let r = lint_str("fmtinj", "public f(id) {\n\tnew said[192];\n\tread_args(said, charsmax(said));\n\tclient_print(0, print_chat, said);\n}\n");
        assert!(r.contains(&"format_injection"));
        let ok = lint_str("fmtok", "public f(id) {\n\tnew said[192];\n\tread_args(said, charsmax(said));\n\tclient_print(0, print_chat, \"%s\", said);\n}\n");
        assert!(!ok.contains(&"format_injection"));
    }

    #[test]
    fn empty_statement_and_dowhile() {
        let r = lint_str("empt", "public f(id) {\n\tif (is_user_alive(id));\n\t\tuser_kill(id);\n}\n");
        assert!(r.contains(&"empty_statement"));
        let ok = lint_str("dowhile", "public f() {\n\tnew i = 0;\n\tdo {\n\t\ti++;\n\t}\n\twhile (i < 3);\n}\n");
        assert!(!ok.contains(&"empty_statement"));
    }

    #[test]
    fn client_command_handled_rule() {
        let r = lint_str("cch", "public client_command(id) {\n\tif (id) {\n\t\treturn PLUGIN_HANDLED;\n\t}\n\treturn PLUGIN_CONTINUE;\n}\n");
        assert!(r.contains(&"client_command_handled"));
        let ok = lint_str("cchok", "public client_command(id) {\n\tif (id) {\n\t\treturn PLUGIN_HANDLED_MAIN;\n\t}\n\treturn PLUGIN_CONTINUE;\n}\n");
        assert!(!ok.contains(&"client_command_handled"));
    }

    #[test]
    fn model_not_precached_rule() {
        let r = lint_str("mdl", "public fw_spawn(ent) {\n\tentity_set_model(ent, \"models/custom/crate.mdl\")\n}\n");
        assert!(r.contains(&"model_not_precached"));
        let ok = lint_str("mdlok", "public plugin_precache() {\n\tprecache_model(\"models/custom/crate.mdl\")\n}\npublic fw_spawn(ent) {\n\tentity_set_model(ent, \"models/custom/crate.mdl\")\n}\n");
        assert!(!ok.contains(&"model_not_precached"));
    }

    #[test]
    fn entity_leak_rule() {
        let r = lint_str("leak", "public fw_kill(id) {\n\tnew ent = create_entity(\"info_target\");\n\tif (!ent) return;\n}\n");
        assert!(r.contains(&"entity_leak"));
        let ok = lint_str("leakok", "public fw_kill(id) {\n\tnew ent = create_entity(\"info_target\");\n\tif (!ent) return;\n\tremove_entity(ent);\n}\n");
        assert!(!ok.contains(&"entity_leak"));
    }

    #[test]
    fn callback_not_defined_rule() {
        let r = lint_str("cbnd", "public plugin_init() {\n\tregister_clcmd(\"say /vip\", \"cmd_vip\");\n}\npublic cmdVip(id) {\n\treturn PLUGIN_HANDLED;\n}\n");
        assert!(r.contains(&"callback_not_defined"));
        let ok = lint_str("cbndok", "public plugin_init() {\n\tregister_clcmd(\"say /vip\", \"cmd_vip\");\n}\npublic cmd_vip(id) {\n\treturn PLUGIN_HANDLED;\n}\n");
        assert!(!ok.contains(&"callback_not_defined"));
    }

    #[test]
    fn deprecated_and_define_rules() {
        let r = lint_str("depr", "public f() {\n\tnew hash[34];\n\tmd5(\"x\", hash);\n}\n");
        assert!(r.contains(&"deprecated_symbols"));
        let r2 = lint_str("defres", "#define MAX_PLAYERS 32\nnew g_hp[MAX_PLAYERS + 1];\n");
        assert!(r2.contains(&"define_reserved_const"));
    }

    #[test]
    fn geoip_code_overflow_rule() {
        let r = lint_str("geo1", "public f(ip[16]) {\n\tnew code[3];\n\tgeoip_code2(ip, code);\n}\n");
        assert!(r.contains(&"geoip_code_overflow"));
        let r2 = lint_str("geo2", "public f(ip[16]) {\n\tnew code[4];\n\tgeoip_code3(ip, code);\n}\n");
        assert!(r2.contains(&"geoip_code_overflow"));
        // the _ex variants are the documented-safe replacement - must not flag
        let ok = lint_str("geook", "public f(ip[16]) {\n\tnew code[3];\n\tgeoip_code2_ex(ip, code);\n}\n");
        assert!(!ok.contains(&"geoip_code_overflow"));
    }

    #[test]
    fn string_assign_rule() {
        let r = lint_str("strassign", "public f() {\n\tnew msg[8];\n\tmsg = \"Hello World!\";\n}\n");
        assert!(r.contains(&"string_assign"));
        let ok = lint_str("strassignok", "public f() {\n\tnew msg[16];\n\tcopy(msg, charsmax(msg), \"Hello World!\");\n}\n");
        assert!(!ok.contains(&"string_assign"));
        // a literal that fits is legal Pawn
        let ok3 = lint_str("strassignfits", "public f() {\n\tnew msg[16];\n\tmsg = \"Hello\";\n}\n");
        assert!(!ok3.contains(&"string_assign"));
        let ok2 = lint_str("strassigndecl", "new g_prefix[] = \"[ZP]\";\npublic f() {\n}\n");
        assert!(!ok2.contains(&"string_assign"));
    }

    #[test]
    fn array_index_oob_rule() {
        // exact size as index - classic off-by-one (valid range is 0..size-1)
        let r = lint_str("oob1", "public f() {\n\tnew Players[32];\n\tPlayers[32] = 15;\n}\n");
        assert!(r.contains(&"array_index_oob"));
        // negative literal index
        let r2 = lint_str("oob2", "public f() {\n\tnew Players[32];\n\tPlayers[-1] = 6;\n}\n");
        assert!(r2.contains(&"array_index_oob"));
        // in-bounds access -> not flagged
        let ok = lint_str("oobok", "public f() {\n\tnew Players[32];\n\tPlayers[31] = 15;\n}\n");
        assert!(!ok.contains(&"array_index_oob"));
        // the declaration line itself must never self-flag
        let ok2 = lint_str("oobdecl", "public f() {\n\tnew Players[32];\n}\n");
        assert!(!ok2.contains(&"array_index_oob"));
        // dynamic (variable) index can't be statically checked - must not flag
        let ok3 = lint_str("oobdyn", "public f(i) {\n\tnew Players[32];\n\tPlayers[i] = 15;\n}\n");
        assert!(!ok3.contains(&"array_index_oob"));
        // regression: a later array in a multi-var `new` statement has no leading `new` of
        // its own (`new name[32], authid[32]`) - must not be misread as an access to itself
        let ok4 = lint_str("oobmultidecl", "public f() {\n\tnew name[32], authid[32];\n}\n");
        assert!(!ok4.contains(&"array_index_oob"));
        // regression: an array parameter in a function signature is a declaration too
        let ok5 = lint_str("oobsig", "public f(id, msg[128]) {\n\treturn 1;\n}\n");
        assert!(!ok5.contains(&"array_index_oob"));
        // a comparison (read, not write) is intentionally out of scope - no false negative claim
        let ok6 = lint_str("oobread", "public f() {\n\tnew Players[32];\n\tif (Players[32] > 0) {\n\t\treturn 1;\n\t}\n\treturn 0;\n}\n");
        assert!(!ok6.contains(&"array_index_oob"));
        // regression (found validating against a real 542-file plugin corpus, sh_uchiha.sma):
        // the same name declared with two DIFFERENT sizes in two unrelated local scopes must
        // not be bound-checked against either size - the whole-file array_sizes map can't tell
        // which declaration is in scope at the access site, so a name with conflicting sizes
        // is ambiguous and must be skipped entirely rather than checked against a stale value.
        let ok7 = lint_str("oobambiguous",
            "public f() {\n\tnew parm[1];\n\tparm[0] = 1;\n}\npublic g() {\n\tnew parm[2];\n\tparm[0] = 1;\n\tparm[1] = 2;\n}\n");
        assert!(!ok7.contains(&"array_index_oob"));
    }

    #[test]
    fn array_compare_by_ref_rule() {
        let r = lint_str("arrcmp", "public f() {\n\tnew arrayOne[3];\n\tnew arrayTwo[3];\n\tif (arrayOne == arrayTwo) {\n\t\treturn 1;\n\t}\n\treturn 0;\n}\n");
        assert!(r.contains(&"array_compare_by_ref"));
        // element-by-element compare is the correct idiom -> not flagged
        let ok = lint_str("arrcmpok", "public f() {\n\tnew arrayOne[3];\n\tnew arrayTwo[3];\n\tif (arrayOne[0] == arrayTwo[0]) {\n\t\treturn 1;\n\t}\n\treturn 0;\n}\n");
        assert!(!ok.contains(&"array_compare_by_ref"));
        // scalar comparison must never be flagged
        let ok2 = lint_str("arrcmpscalar", "public f(a, b) {\n\tif (a == b) {\n\t\treturn 1;\n\t}\n\treturn 0;\n}\n");
        assert!(!ok2.contains(&"array_compare_by_ref"));
    }

    #[test]
    fn div_by_runtime_rule() {
        let r = lint_str("div", "public f(total) {\n\tnew share = total / get_playersnum();\n\treturn share;\n}\n");
        assert!(r.contains(&"div_by_runtime"));
        // '%' and '/' inside strings must not fire
        let ok = lint_str("divok", "public f(id) {\n\tclient_print(id, print_chat, \"hp: %d / max\", 100);\n}\n");
        assert!(!ok.contains(&"div_by_runtime"));
    }

    #[test]
    fn set_ham_param_mismatch_rule() {
        // Ham_TakeDamage's parameter #4 is Float:damage - SetHamParamInteger there is wrong
        let bad = lint_str("shp1",
            "public plugin_init() {\n\tRegisterHam(Ham_TakeDamage, \"player\", \"fw_Dmg\", 0);\n}\npublic fw_Dmg(this, inflictor, attacker, Float:damage, dt) {\n\tSetHamParamInteger(4, 100);\n\treturn HAM_HANDLED;\n}\n");
        assert!(bad.contains(&"set_ham_param_mismatch"));
        // parameter #3 (idattacker) is int/entity - SetHamParamFloat there is wrong
        let bad2 = lint_str("shp2",
            "public plugin_init() {\n\tRegisterHam(Ham_TakeDamage, \"player\", \"fw_Dmg2\", 0);\n}\npublic fw_Dmg2(this, inflictor, attacker, Float:damage, dt) {\n\tSetHamParamFloat(3, 0.0);\n\treturn HAM_HANDLED;\n}\n");
        assert!(bad2.contains(&"set_ham_param_mismatch"));
        // correctly matched setter/position pairs -> not flagged
        let ok = lint_str("shpok",
            "public plugin_init() {\n\tRegisterHam(Ham_TakeDamage, \"player\", \"fw_Dmg3\", 0);\n}\npublic fw_Dmg3(this, inflictor, attacker, Float:damage, dt) {\n\tSetHamParamFloat(4, 25.0);\n\tSetHamParamInteger(3, 2);\n\treturn HAM_HANDLED;\n}\n");
        assert!(!ok.contains(&"set_ham_param_mismatch"));
        // regression: Ham_TraceAttack's Float:direction[3] (forward param #4) occupies THREE
        // consecutive which-slots (4,5,6), one per vector component - not a single slot
        // followed by int slots. Real corpus bug: an earlier table version flagged this.
        let ok2 = lint_str("shpvec",
            "public plugin_init() {\n\tRegisterHam(Ham_TraceAttack, \"player\", \"fw_Trace\", 0);\n}\npublic fw_Trace(victim, attacker, Float:damage, Float:direction[3], tracehandle, damage_type) {\n\tSetHamParamFloat(4, direction[0]);\n\tSetHamParamFloat(5, direction[1]);\n\tSetHamParamFloat(6, direction[2]);\n\treturn HAM_IGNORED;\n}\n");
        assert!(!ok2.contains(&"set_ham_param_mismatch"));
    }

    #[test]
    fn remove_entity_in_damage_hook_rule() {
        // synchronous remove_entity inside a TakeDamage hook -> flagged
        let bad = lint_str("rmdmg",
            "public plugin_init() {\n\tRegisterHam(Ham_TakeDamage, \"info_target\", \"fw_Dmg\");\n}\npublic fw_Dmg(ent, i, a, Float:d, dt) {\n\tremove_entity(ent);\n\treturn HAM_SUPERCEDE;\n}\n");
        assert!(bad.contains(&"remove_entity_in_damage_hook"));
        // deferred removal (remove lives in the task callback) -> not flagged
        let ok = lint_str("rmdmgok",
            "public plugin_init() {\n\tRegisterHam(Ham_TakeDamage, \"info_target\", \"fw_Dmg\");\n}\npublic fw_Dmg(ent, i, a, Float:d, dt) {\n\tset_task(0.1, \"task_rm\", ent);\n\treturn HAM_SUPERCEDE;\n}\npublic task_rm(ent) {\n\tremove_entity(ent);\n}\n");
        assert!(!ok.contains(&"remove_entity_in_damage_hook"));
        // FL_KILLME (safe engine-deferred) -> not flagged
        let ok2 = lint_str("rmdmgkill",
            "public plugin_init() {\n\tRegisterHam(Ham_TakeDamage, \"info_target\", \"fw_Dmg2\");\n}\npublic fw_Dmg2(ent, i, a, Float:d, dt) {\n\tset_pev(ent, pev_flags, pev(ent, pev_flags) | FL_KILLME);\n\treturn HAM_SUPERCEDE;\n}\n");
        assert!(!ok2.contains(&"remove_entity_in_damage_hook"));
        // Ham_Touch self-remove (ubiquitous safe pickup idiom) -> intentionally NOT flagged
        let ok3 = lint_str("rmtouch",
            "public plugin_init() {\n\tRegisterHam(Ham_Touch, \"info_target\", \"fw_Tch\");\n}\npublic fw_Tch(ent, other) {\n\tremove_entity(ent);\n}\n");
        assert!(!ok3.contains(&"remove_entity_in_damage_hook"));
    }
    #[test]
    fn ham_attacker_entity_flagged() {
        let r = lint_str("hamatk1", "public fw_Boom(ent) {\n\tnew target = 1;\n\tExecuteHamB(Ham_TakeDamage, target, ent, ent, 50.0, DMG_BLAST);\n}\n");
        assert!(r.contains(&"ham_attacker_entity"));
        let ok = lint_str("hamatk2", "public fw_Boom(ent, owner) {\n\tnew target = 1;\n\tExecuteHamB(Ham_TakeDamage, target, ent, owner, 50.0, DMG_BLAST);\n}\n");
        assert!(!ok.contains(&"ham_attacker_entity"));
    }

    #[test]
    fn remove_entity_in_callback_flagged() {
        let r = lint_str("rmcb1", "public fw_RocketThink(ent) {\n\tremove_entity(ent);\n}\n");
        assert!(r.contains(&"remove_entity_in_callback"));
        let ok = lint_str("rmcb2", "public fw_RocketThink(ent) {\n\tset_pev(ent, pev_flags, pev(ent, pev_flags) | FL_KILLME);\n}\n");
        assert!(!ok.contains(&"remove_entity_in_callback"));
    }

    // Caso real: zp50_gamemode_chaos:216 derrubou o servidor com SIGSEGV em
    // fakemeta!get_tr2+228 por chamar TR_flFraction com 2 argumentos.
    #[test]
    fn tr2_missing_byref_flagged() {
        let r = lint_str("tr2a", "public f() {\n\tif (get_tr2(0, TR_flFraction) < 1.0) {}\n}\n");
        assert!(r.contains(&"tr2_missing_byref"));
        let r2 = lint_str("tr2b", "public f() {\n\tnew Float:o[3];\n\tget_tr2(trace, TR_vecEndPos);\n}\n");
        assert!(r2.contains(&"tr2_missing_byref"));
        // forma correta (3 argumentos) e membros inteiros nao sao marcados
        let ok = lint_str("tr2c", "public f() {\n\tnew Float:frac;\n\tget_tr2(0, TR_flFraction, frac);\n\tif (frac < 1.0) {}\n}\n");
        assert!(!ok.contains(&"tr2_missing_byref"));
        let ok2 = lint_str("tr2d", "public f() {\n\tif (get_tr2(0, TR_StartSolid)) {}\n}\n");
        assert!(!ok2.contains(&"tr2_missing_byref"));
    }

    // Caso real: zp50_objective_remover / zp50_buy_zones / zp50_gameplay_fixes
    // liberavam a edict dentro do FM_Spawn dela via engfunc(EngFunc_RemoveEntity),
    // e o server caia em engine_i486.so!SV_movestep.
    #[test]
    fn remove_entity_in_spawn_callback_flagged() {
        let r = lint_str("rmspawn1", "public fw_Spawn(entity) {\n\tengfunc(EngFunc_RemoveEntity, entity);\n}\n");
        assert!(r.contains(&"remove_entity_in_callback"));
        let ok = lint_str("rmspawn2", "public fw_Spawn(entity) {\n\tset_pev(entity, pev_flags, pev(entity, pev_flags) | FL_KILLME);\n}\n");
        assert!(!ok.contains(&"remove_entity_in_callback"));
    }

    // Caso real: habilidade custom de dash/knockback sobrescrevia pev_velocity
    // inteiro, apagando queda/impulso de pulo em vez de somar ao vetor atual.
    #[test]
    fn velocity_overwrite_no_add_flagged() {
        let r = lint_str("vel1", "public dash(id) {\n\tnew Float:v[3];\n\tv[0] = 500.0;\n\tset_pev(id, pev_velocity, v);\n}\n");
        assert!(r.contains(&"velocity_overwrite_no_add"));
        let ok = lint_str("vel2", "public dash(id) {\n\tnew Float:v[3];\n\tpev(id, pev_velocity, v);\n\tv[0] += 500.0;\n\tset_pev(id, pev_velocity, v);\n}\n");
        assert!(!ok.contains(&"velocity_overwrite_no_add"));
    }

    #[test]
    fn zp_menu_text_add_outside_select_pre_flagged() {
        let r = lint_str("zpmtx1", "public zp_fw_items_select(id, itemid) {\n\tzp_items_menu_text_add(\"(buffed)\");\n}\n");
        assert!(r.contains(&"zp_menu_text_add_outside_select_pre"));
        let ok = lint_str("zpmtx2", "public zp_fw_items_select_pre(id, itemid, ignorecost) {\n\tzp_items_menu_text_add(\"(buffed)\");\n\treturn ZP_ITEM_AVAILABLE;\n}\n");
        assert!(!ok.contains(&"zp_menu_text_add_outside_select_pre"));
        // one level deep: local helper invoked from the matching select_pre forward is ok
        let ok2 = lint_str("zpmtx3", "check_limit(id, classid) {\n\tzp_class_zombie_menu_text_add(\"[full]\");\n\treturn ZP_CLASS_NOT_AVAILABLE;\n}\npublic zp_fw_class_zombie_select_pre(id, classid) {\n\treturn check_limit(id, classid);\n}\n");
        assert!(!ok2.contains(&"zp_menu_text_add_outside_select_pre"));
    }

    #[test]
    fn zp_maxhealth_arg_order_flagged() {
        let r = lint_str("zpmh1", "public f(id, classid) {\n\tnew hp = zp_class_zombie_get_max_health(classid, id);\n}\n");
        assert!(r.contains(&"zp_maxhealth_arg_order"));
        let ok = lint_str("zpmh2", "public f(id, classid) {\n\tnew hp = zp_class_zombie_get_max_health(id, classid);\n}\n");
        assert!(!ok.contains(&"zp_maxhealth_arg_order"));
        let r2 = lint_str("zpmh3", "public f(id, classid) {\n\tnew hp = zp_class_human_get_max_health(classid, id);\n}\n");
        assert!(r2.contains(&"zp_maxhealth_arg_order"));
    }

    #[test]
    fn cmd_injection_read_argv_flagged() {
        let r = lint_str("inj1", "public cmd_say(id) {\n\tnew arg[64];\n\tread_argv(1, arg, 63);\n\tclient_cmd(id, arg);\n}\n");
        assert!(r.contains(&"cmd_injection_read_argv"));
        let r2 = lint_str("inj2", "public cmd_say(id) {\n\tnew arg[64];\n\tread_args(arg, 63);\n\tserver_cmd(arg);\n}\n");
        assert!(r2.contains(&"cmd_injection_read_argv"));
        let ok = lint_str("inj3", "public cmd_say(id) {\n\tnew arg[64];\n\tread_argv(1, arg, 63);\n\tclient_print(id, print_chat, \"%s\", arg);\n}\n");
        assert!(!ok.contains(&"cmd_injection_read_argv"));
    }

    #[test]
    fn remove_in_ent_loop_flagged() {
        let r = lint_str("rmloop1", "public cleanup() {\n\tnew ent = -1;\n\twhile ((ent = find_ent_by_class(ent, \"my_class\"))) {\n\t\tremove_entity(ent);\n\t}\n}\n");
        assert!(r.contains(&"remove_in_ent_loop"));
        let ok = lint_str("rmloop2", "public cleanup() {\n\tnew ent = -1;\n\twhile ((ent = find_ent_by_class(ent, \"my_class\"))) {\n\t\tset_pev(ent, pev_flags, pev(ent, pev_flags) | FL_KILLME);\n\t}\n}\n");
        assert!(!ok.contains(&"remove_in_ent_loop"));
    }

    #[test]
    fn damage_in_sphere_loop_flagged() {
        let r = lint_str("sphere1", "public blast(ent, origin[3]) {\n\tnew id = -1;\n\twhile ((id = find_ent_in_sphere(id, origin, 100.0))) {\n\t\tExecuteHamB(Ham_TakeDamage, id, ent, 0, 10.0, DMG_BLAST);\n\t}\n}\n");
        assert!(r.contains(&"damage_in_sphere_loop"));
        let ok = lint_str("sphere2", "public blast(ent, origin[3]) {\n\tnew id = -1;\n\twhile ((id = find_ent_in_sphere(id, origin, 100.0))) {\n\t\tzp_colored_print(id, \"boom\");\n\t}\n}\n");
        assert!(!ok.contains(&"damage_in_sphere_loop"));
    }

    #[test]
    fn callback_families_must_be_public_and_defined() {
        // register_event callback that is not defined -> callback_not_defined
        let missing = lint_str("cbev1", "public plugin_init() {\n\tregister_event(\"DeathMsg\", \"event_death\", \"a\");\n}\n");
        assert!(missing.contains(&"callback_not_defined"));

        // defined but not public -> registered_callback_public
        let nonpub = lint_str("cbev2", "public plugin_init() {\n\tregister_event(\"DeathMsg\", \"event_death\", \"a\");\n}\nevent_death() {\n\treturn PLUGIN_CONTINUE;\n}\n");
        assert!(nonpub.contains(&"registered_callback_public"));

        // RegisterHam's callback is the third argument
        let ham = lint_str("cbham", "public plugin_init() {\n\tRegisterHam(Ham_TakeDamage, \"player\", \"fw_Dmg\");\n}\nfw_Dmg() {\n\treturn HAM_IGNORED;\n}\n");
        assert!(ham.contains(&"registered_callback_public"));

        // a commented-out registration is not a registration
        let commented = lint_str("cbcmt", "// register_event(\"DeathMsg\", \"event_death\", \"a\");\npublic plugin_init() {\n}\n");
        assert!(!commented.contains(&"callback_not_defined"));

        // public definition -> clean
        let ok = lint_str("cbok", "public plugin_init() {\n\tregister_event(\"DeathMsg\", \"event_death\", \"a\");\n}\npublic event_death() {\n\treturn PLUGIN_CONTINUE;\n}\n");
        assert!(!ok.contains(&"callback_not_defined"));
        assert!(!ok.contains(&"registered_callback_public"));
    }

    #[test]
    fn menu_handler_must_return_plugin_handled() {
        let r = lint_str("menu1", "public plugin_init() {\n\tmenu_create(\"Menu\", \"handler\");\n}\npublic handler(id, menu, item) {\n\treturn PLUGIN_CONTINUE;\n}\n");
        assert!(r.contains(&"menu_handler_handled"));
        let ok = lint_str("menu2", "public plugin_init() {\n\tmenu_create(\"Menu\", \"handler\");\n}\npublic handler(id, menu, item) {\n\treturn PLUGIN_HANDLED;\n}\n");
        assert!(!ok.contains(&"menu_handler_handled"));
    }

    #[test]
    fn get_user_msgid_in_precache() {
        let r = lint_str("msgpre1", "public plugin_precache() {\n\tnew id = get_user_msgid(\"TextMsg\");\n}\n");
        assert!(r.contains(&"get_user_msgid_in_precache"));
        let ok = lint_str("msgpre2", "public plugin_init() {\n\tnew id = get_user_msgid(\"TextMsg\");\n}\n");
        assert!(!ok.contains(&"get_user_msgid_in_precache"));
    }

    #[test]
    fn duplicate_include_in_both_quote_styles() {
        let r = lint_str("incdup", "#include <amxmodx>\n#include \"amxmodx.inc\"\n#include <cstrike>\n");
        assert!(r.contains(&"duplicate_include"));
        let ok = lint_str("incok", "#include <amxmodx>\n#include <cstrike>\n");
        assert!(!ok.contains(&"duplicate_include"));
    }

    #[test]
    fn unknown_pragma_flagged() {
        let r = lint_str("pragma1", "#pragma tabize 4\npublic f() {\n}\n");
        assert!(r.contains(&"unknown_pragma"));
        let ok = lint_str("pragma2", "#pragma tabsize 4\n#pragma dynamic 32768\npublic f() {\n}\n");
        assert!(!ok.contains(&"unknown_pragma"));
    }

    #[test]
    fn sizeof_scalar_flagged() {
        let r = lint_str("sizeof1", "public f() {\n\tnew x;\n\tnew buf[sizeof x];\n}\n");
        assert!(r.contains(&"sizeof_scalar"));
        // an array declaration is not a scalar
        let ok = lint_str("sizeof2", "public f() {\n\tnew arr[8];\n\tnew buf[sizeof arr];\n}\n");
        assert!(!ok.contains(&"sizeof_scalar"));
    }

    #[test]
    fn handle_leak_covers_new_families_but_not_globals() {
        let r = lint_str("hl1", "public f() {\n\tnew tr = create_tr2();\n\ttrace_line(0, v1, v2, v3);\n}\n");
        assert!(r.contains(&"handle_leak"));
        let r2 = lint_str("hl2", "public f() {\n\tnew Handle:h = SQL_Connect(t, e, err, 255);\n}\n");
        assert!(r2.contains(&"handle_leak"));
        let ok = lint_str("hl3", "public f() {\n\tnew tr = create_tr2();\n\ttrace_line(0, v1, v2, v3);\n\tfree_tr2(tr);\n}\n");
        assert!(!ok.contains(&"handle_leak"));
        // a global handle is plugin-lifetime, not a per-call leak
        let global = lint_str("hl4", "new Handle:g_db;\npublic f() {\n}\n");
        assert!(!global.contains(&"handle_leak"));
        // ownership handed to a global is not a leak in this function
        let escaped = lint_str("hl5", "new Handle:g_db;\npublic f() {\n\tnew Handle:h = SQL_Connect(t, e, err, 255);\n\tg_db = h;\n}\n");
        assert!(!escaped.contains(&"handle_leak"));
    }

    #[test]
    fn resource_leak_on_early_return() {
        let r = lint_str(
            "pathleak",
            "public f(cond) {\n\tnew h = fopen(\"x\", \"r\")\n\tif (!h) return\n\tif (cond) return\n\tfclose(h)\n}\n",
        );
        assert!(r.contains(&"resource_leak_on_return"));
        let ok = lint_str(
            "pathleakok",
            "public f() {\n\tnew h = fopen(\"x\", \"r\")\n\tif (!h) return\n\tfclose(h)\n}\n",
        );
        assert!(!ok.contains(&"resource_leak_on_return"));
    }

    #[test]
    fn handle_use_after_destroy_covers_sql() {
        let r = lint_str("huad1", "public f() {\n\tnew Handle:h = SQL_Connect(t, e, err, 255);\n\tSQL_FreeHandle(h);\n\tSQL_Execute(h);\n}\n");
        assert!(r.contains(&"handle_use_after_destroy"));
        let ok = lint_str("huad2", "public f() {\n\tnew Handle:h = SQL_Connect(t, e, err, 255);\n\tSQL_Execute(h);\n\tSQL_FreeHandle(h);\n}\n");
        assert!(!ok.contains(&"handle_use_after_destroy"));
    }

    #[test]
    fn nested_comment_rule() {
        let bad = lint_str("nc1", "/* outer /* inner */\npublic f() {}\n");
        assert!(bad.contains(&"nested_comment"));
        // Pawn's `//*` is a single-line comment, not an open block comment; strings stay ignored too.
        let ok = lint_str(
            "nc2",
            "//* banner /* not nested\npublic f() {\n\tnew s[] = \"/* literal /*\";\n}\n/* clean */\n",
        );
        assert!(!ok.contains(&"nested_comment"));
    }

    #[test]
    fn sql_thread_signature_rule() {
        let bad = lint_str(
            "sqlsig1",
            "public f(Handle:t) {\n\tSQL_ThreadQuery(t, \"qh\", \"SELECT 1\");\n}\npublic qh(fs, Handle:q, err[], errnum, data[], size, Float:qt, extra) {\n}\n",
        );
        assert!(bad.contains(&"sql_thread_signature"));
        let ok = lint_str(
            "sqlsig2",
            "public f(Handle:t) {\n\tSQL_ThreadQuery(t, \"qh\", \"SELECT 1\");\n}\npublic qh(fs, Handle:q, err[], errnum, data[], size, Float:qt) {\n}\n",
        );
        assert!(!ok.contains(&"sql_thread_signature"));
    }

    #[test]
    fn cvar_pointer_null_rule() {
        let bad = lint_str(
            "cvarnull1",
            "public f() {\n\tnew p = get_cvar_pointer(\"sv_gravity\");\n\treturn get_pcvar_num(p);\n}\n",
        );
        assert!(bad.contains(&"cvar_pointer_null"));
        let ok = lint_str(
            "cvarnull2",
            "public f() {\n\tnew p = get_cvar_pointer(\"sv_gravity\");\n\tif (!p) return 0;\n\treturn get_pcvar_num(p);\n}\n",
        );
        assert!(!ok.contains(&"cvar_pointer_null"));
        let ok_cond = lint_str(
            "cvarnull3",
            "public f() {\n\tnew p = get_cvar_pointer(\"sv_gravity\");\n\tif (p && get_pcvar_num(p)) return 1;\n\treturn 0;\n}\n",
        );
        assert!(!ok_cond.contains(&"cvar_pointer_null"));
    }

    #[test]
    fn param_lists_follow_the_enclosing_function() {
        use super::{enclosing_param_lists, is_unsized_param};
        let src = "new g_tag[] = \"x\"\nforward ready(const who[])\nstock a(id,\n\tname[] = \"\",\n\tlen)\n{\n\tif (id) { len++ }\n\tuse(name)\n}\n#if defined X\nstock b(out[]) {\n#else\nstock b(out[32]) {\n#endif\n}\npublic c(id)\n{\n\tuse(id)\n}\nstock d(id, tag[]) { use(tag) }\n";
        let lines: Vec<&str> = src.lines().collect();
        let params = enclosing_param_lists(&lines, '^');
        assert!(is_unsized_param(&params[7], "name"));
        assert!(!is_unsized_param(&params[7], "ame"));
        assert!(!is_unsized_param(&params[7], "who"));
        let c = lines.iter().position(|l| l.contains("use(id)")).unwrap();
        assert_eq!(params[c], "id,");
        assert!(is_unsized_param(params.last().unwrap(), "tag"));
    }

    #[test]
    fn path_traversal_rule() {
        let bad_direct = lint_str(
            "pathtrav1",
            "public cmd_cfg(id) {\n\tnew arg[64];\n\tread_argv(1, arg, charsmax(arg));\n\tnew fp = fopen(arg, \"r\");\n\tif (fp) fclose(fp);\n}\n",
        );
        assert!(bad_direct.contains(&"path_traversal"));
        let bad_fmt = lint_str(
            "pathtrav2",
            "public cmd_cfg(id) {\n\tnew name[32], path[128];\n\tget_user_name(id, name, charsmax(name));\n\tformatex(path, charsmax(path), \"addons/amxmodx/data/%s.txt\", name);\n\tdelete_file(path);\n}\n",
        );
        assert!(bad_fmt.contains(&"path_traversal"));
        let ok = lint_str(
            "pathtrav3",
            "public cmd_cfg(id) {\n\tnew arg[64], path[128];\n\tread_argv(1, arg, charsmax(arg));\n\tif (contain(arg, \"..\") != -1) return;\n\tformatex(path, charsmax(path), \"addons/amxmodx/data/%s.txt\", arg);\n\tdelete_file(path);\n}\n",
        );
        assert!(!ok.contains(&"path_traversal"));
    }
}
