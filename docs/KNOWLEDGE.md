# zplint Knowledge Base

Curated from web research (July 2026): AMXX compiler sources, AlliedModders wiki/forums,
amxmodx.org API docs, CompuPhase Pawn docs, ZP 5.0 official sources. 118 raw findings from
8 research angles, deduped and organized by category. A second pass (October 2026) covered
the Biome analyzer model and every bundled include; its gap matrix and backlog live in
`docs/BIOME_PARITY.md`, and the rules it shipped are in section 10 below. Each entry:
problem → consequence → detection notes → sources. Entries marked `[rule: <id>]` are
implemented as zplint detectors.

Meta-constraint: amxxpc (libpc300) defines warnings **200–234 only** (verified in
`compiler/libpc300/sc5-in.scp`; the array ends at 234 "recursive function"). Codes 235–240
exist only in the SA-MP fork. zplint must never reference codes >234 as amxxpc warnings.

---

## 1. Compile Errors (fatal, amxxpc)

### 1.1 Unbalanced braces (errors 054 / 030 / 010 / 004 / 055) `[rule: unbalanced_braces]`
The most common compile-failure family. Extra `}` → "error 054: unmatched closing brace";
missing `}` → "error 030: compound statement not closed at the end of file". A missing brace
in one function cascades into error 010 ("invalid function or declaration") and error 004 for
every function BELOW it — the true error is usually in the function *above* the reported line.
Detection: strip comments + string/char literals (Pawn escape is `^`), count `{`/`}`; depth <0
at any point = 054 candidate at that line; depth >0 at EOF = 030, report last unclosed `{`.
Sources: https://github.com/pawn-lang/compiler/blob/master/source/compiler/sc5.c ·
https://sampwiki.blast.hk/wiki/Errors_List · https://sampforum.blast.hk/showthread.php?tid=376412

### 1.2 String compared with `==`/`!=` (error 033) `[rule: string_literal_compare]`
Pawn cannot compare arrays with relational operators; `if (name == "admin")` gives
"error 033: array must be indexed" or compares addresses (always false). Use `equal()`/`equali()`.
Detection: `[=!]=\s*"` in conditions; exclude single-quoted char comparisons (`s[0] == 'x'` is valid).
Sources: https://forums.alliedmods.net/showthread.php?t=90368 · https://wiki.alliedmods.net/Pawn_tutorial

### 1.3 Direct string assignment (errors 047 / 006) `[rule: string_assign]`
`msg = "Hello World!"` outside a declaration only compiles when array sizes match exactly;
longer literal → "error 047: array sizes do not match". Documented safe form:
`copy(dest, charsmax(dest), "text")`. Detection: `^ident = "lit"` on non-declaration lines.
Sources: https://wiki.alliedmods.net/Pawn_tutorial · https://sampwiki.blast.hk/wiki/Errors_List

### 1.4 `else (cond)` instead of `else if (cond)` (errors 029/010/076) `[rule: else_paren]`
`else (item == 1) { }` parses the parenthesized expression as a statement and derails the
parser. Near-zero false-positive regex: `\belse\s*\(`.
Sources: https://sampforum.blast.hk/showthread.php?tid=376412

### 1.5 Semicolon after header / rogue semicolon (errors 055 / 036) `[rule: empty_statement]`
`public foo();` followed by `{` → error 055. `if (cond);` → empty statement; the block below
always runs — a logic bug even when it compiles.
Sources: https://sampwiki.blast.hk/wiki/Errors_List

### 1.6 Unterminated string literal (error 037) `[rule: unterminated_string]`
Missing closing quote; followed by a cascade of bogus errors on the same line. Detection:
odd count of unescaped `"` per line (handle `^"` and `\"` escapes).
Sources: https://github.com/pawn-lang/compiler/blob/master/source/compiler/sc5.c

### 1.7 Input line too long (error 075) `[rule: line_too_long]`
Line length limit applies AFTER macro substitution; backslash continuation does NOT help
(continued lines are joined into one logical line). Old amxxpc (1.8.2) is stricter; AMXX 1.9
raised the limit. Typical trigger: giant format()/SQL strings.
Sources: https://sampforum.blast.hk/showthread.php?tid=411657 ·
https://wiki.alliedmods.net/AMX_Mod_X_1.9_API_Changes

### 1.8 Missing #include for native prefix (error 017) 
"error 017: undefined symbol" — most-asked compile error. Map: `cs_*` → `<cstrike>`,
`pev/set_pev/engfunc/dllfunc` → `<fakemeta>`, `RegisterHam/ExecuteHam/Ham_*` → `<hamsandwich>`,
`set_user_health/set_user_gravity` → `<fun>`, `entity_get_*/find_ent_by_class` → `<engine>`,
`SQL_*` → `<sqlx>`, `zp_*` → zombieplague/zp50 includes. Also caused by UTF-8 BOM before
the first `#include`. (Not yet a detector: needs an accurate prefix→include table to stay FP-safe.)
Sources: https://forums.alliedmods.net/archive/index.php/t-292177.html

### 1.9 Unbalanced preprocessor #if/#endif (errors 026 / 060 / 061) `[rule: unbalanced_preprocessor]`
`#endif`/`#else` with no open `#if` → error 026; missing `#endif` corrupts the rest of the
parse; two `#else` in one frame → 060; `#elseif` after `#else` → 061. Frequent in ZP plugins
with `#if defined ZP50_SUPPORT` blocks copied incompletely. Detection: directive stack scan.
Sources: https://github.com/pawn-lang/compiler/blob/master/source/compiler/sc5.c

### 1.10 Duplicate global declaration (error 021)
Two `new g_x` globals after merging code. Detection: collect depth-0 declarations, flag
intra-file duplicates. (Deferred: needs enum/const tracking to avoid FPs.)
Sources: https://forums.alliedmods.net/archive/index.php/t-335882.html

### 1.11 Stacked `case` labels — Pawn has NO fallthrough `[rule: stacked_case]`
`case A:` immediately followed by `case B:` is a compile error in Pawn ("error 014/040");
C-style shared bodies need list syntax `case A, B:`. Also `break` at end of case is noise.
Sources: https://www.compuphase.com/pawn/pawnfeatures.htm

### 1.12 Multi-dimensional array initializer mismatch (error 052)
`new a[3][2] = {{...},{...}}` — rows given ≠ declared. Common in hand-edited ZP data tables.
(Deferred: initializer spans multiple lines; needs statement joining.)
Sources: https://github.com/pawn-lang/compiler/blob/master/source/compiler/sc5.c

### 1.13 Array declared with variable size (errors 008/009)
`new list[count]` where count is runtime. Detection needs #define/const/enum table. (Deferred.)
Sources: https://wiki.alliedmods.net/Pawn_tutorial

### 1.14 Known forward with wrong arity (error 025) `[rule: forward_arity]`
`public plugin_init(id)` etc. — heading differs from prototype in the include. Conservative
table: plugin_init/plugin_cfg/plugin_precache/plugin_end/plugin_natives take 0 args;
client_putinserver/client_command/client_infochanged take exactly 1.
Sources: https://sampwiki.blast.hk/wiki/Errors_List · https://forums.alliedmods.net/archive/index.php/t-630.html

### 1.15 Literal out-of-bounds array index `[rule: array_index_oob]`
From the AMXX scripting primer's own worked example: `new Players[32]` has valid slots
0..31, so `Players[32] = 15` (off-by-one, the classic beginner mistake) and `Players[-1] = 6`
are both invalid — amxxpc rejects a constant out-of-range index at compile time
(AMX_ERR_BOUNDS class). zplint checks this ahead of compilation using the whole-file
`name -> declared size` map already built for `string_assign`. Scoped narrowly to WRITES
(`name[N] =`, not reads/comparisons) on non-declaration lines, because a naive access-style
regex misreads later arrays in a multi-var `new a[4], b[32]` statement as an access to
themselves (`b[32]` has no `new` immediately in front of it) — false-positived hundreds of
times on the real-world corpus before this fix; 0 hits after restricting to the write form.
2-D arrays are only bound-checked on their first (outer) index; the second dimension isn't
tracked (deferred, see 1.12).
**Second real-corpus fix:** the shared `array_sizes` map is whole-file and first-declaration-
wins, which is an acceptable approximation for `string_assign` (only makes it more permissive)
but not for OOB bound-checking, which needs the *exact* size. `sh_uchiha.sma` in the 542-file
corpus declares a local `parm[1]` in one function and an unrelated local `parm[2]` in another;
`array_index_oob` used the cached size-1 for both, flagging `parm[1] = 40` (valid for the
size-2 declaration) as out of bounds. Fixed with a second, stricter map
(`array_sizes_unambiguous`) that drops any name seen with two different declared sizes anywhere
in the file, rather than keeping whichever was found first. 0 hits on both corpora after the fix.
Sources: https://www.amxmodx.org/doc/source/scripting/primer.htm (section 2, "Arrays") ·
real-corpus regression case (`sh_uchiha.sma`)

### 1.16 Array compared by reference with ==/!= `[rule: array_compare_by_ref]`
Also from the primer: `if (arrayOne == arrayTwo)` does not compile in Pawn — arrays are
non-scalar, so `==`/`!=` on two bare array identifiers compares references, not contents (the
primer's own example: `if ((arrayOne[0] == arrayTwo[0]) && ...)` is the correct element-wise
form; `equal()`/`equali()` is the idiomatic form for strings). zplint flags `arr1 == arr2` /
`arr1 != arr2` only when BOTH identifiers are in the declared-array-size map and neither is
immediately followed by `[` (which would mean a valid per-element compare). 0 hits on both
validation corpora (542-file real-world collection and the official amxmodx bundled plugins) —
expected, since code that fails to compile does not usually ship, but the check is cheap and a
real safety net for a plugin mid-edit.
Sources: https://www.amxmodx.org/doc/source/scripting/primer.htm (sections 2 and 8, "Arrays" / "Two Dimensional Arrays")

---

## 2. Compiler Warnings That Are Real Bugs

### 2.1 Assignment in condition (warning 211) `[rule: assignment_in_condition]`
`if (g_mode = 1)` assigns then tests. Documented intentional idiom is double parens
`if ((ent = find_ent(...)))` — do not flag it. 
Sources: https://raw.githubusercontent.com/alliedmodders/amxmodx/master/compiler/libpc300/sc5-in.scp ·
https://sampwiki.blast.hk/wiki/Errors_List

### 2.2 Comparison as statement (warning 215) `[rule: comparison_as_statement]`
`g_mode == MODE_SURVIVOR;` — the intended assignment never happens.
Sources: https://raw.githubusercontent.com/alliedmodders/amxmodx/master/compiler/libpc300/sc5-in.scp

### 2.3 Self-assignment (warning 226) `[rule: self_assignment]`
`g_class[id] = g_class[id];` — almost always a typo for a different source variable.
Sources: amxxpc sc5-in.scp (message table)

### 2.4 int literal in Float slot (warning 213) `[rules: set_task_int_interval, pev_float_int]`
Pawn does NOT convert: the integer bit pattern is reinterpreted as IEEE float.
`set_task(10, ...)` schedules ~1.4e-44 s (runs every frame). `set_pev(id, pev_health, 100)`
sets health to ~1.4e-43 (instant death). Float pev fields: health, gravity, maxspeed, speed,
dmg, takedamage, animtime, framerate, scale, renderamt, frame, fuser1-4.
Sources: https://forums.alliedmods.net/archive/index.php/t-263844.html ·
https://github.com/alliedmodders/amxmodx/blob/master/modules/fakemeta/pev.h ·
https://wiki.alliedmods.net/Tags_(Scripting)

### 2.5 Float literal in int slot (reverse 213) `[rule: int_native_float]`
`set_user_health(id, 100.0)` → 1120403456 hp (bit pattern as int). Int-param natives:
set_user_health, set_user_armor, set_user_frags, cs_set_user_money, zp_ammopacks_set.
Sources: http://www.amxmodx.org/doc/source/scripting/primer.htm

### 2.5b engfunc() positional param type mismatch (reverse/forward 213) `[rules: engfunc_int_float, engfunc_float_int]`
`engfunc(type, any:...)` is fully variadic in fakemeta.inc, so amxxpc cannot type-check its
arguments at all — every EngFunc_* selector has its own fixed HLSDK signature (documented as
a comment on the enum member in fakemeta_const.inc) that the compiler never verifies. zplint
checks call-site literals positionally against a table built from those HLSDK signatures:
- `engfunc_int_float` (float literal into an int/entity slot): WalkMove/MoveToOrigin's mode arg,
  TraceLine/TraceHull/TraceModel/TraceSphere/TraceMonsterHull's hull/skip/flag args,
  Write(Byte|Char|Short|Long|Entity)'s value, MessageBegin's msg_dest/msg_type/ed.
- `engfunc_float_int` (int literal into a Float slot): WalkMove's yaw/dist, MoveToOrigin's dist,
  TraceSphere's radius, GetAimVector's speed, EmitSound/EmitAmbientSound's volume/attenuation,
  ParticleEffect's color/count, SetClientMaxspeed's speed, AnimationAutomove's flTime,
  CrosshairAngle's pitch/yaw, RunPlayerMove's forwardmove/sidemove/upmove,
  BuildSoundMsg's volume/attenuation, PlaybackEvent's delay/fparam1/fparam2,
  WriteCoord/WriteAngle's value. `FadeClientVolume`'s 4 args are ALL ints despite reading like
  durations - a real-world corpus hit confirmed `engfunc(EngFunc_WriteCoord, 36)` (bare int,
  reinterpreted as ~5e-44) instead of `36.0`.
Bare `0`/`-0` is exempt in both directions: its bit pattern is identical to `0.0`, so no bug.
Vector (`Float:x[3]`), string, and TraceResult-handle arguments are always passed as variables
in practice (never literals), so those positions are intentionally left unchecked.
Sources: https://raw.githubusercontent.com/alliedmodders/amxmodx/master/plugins/include/fakemeta.inc ·
https://raw.githubusercontent.com/alliedmodders/amxmodx/master/plugins/include/fakemeta_const.inc ·
https://wiki.alliedmods.net/Engine_Functions_(FAKEMETA) ·
https://wiki.alliedmods.net/Tags_(Scripting)

### 2.5c Engine module EV_* constant/native family mismatch `[rule: entity_ev_type_mismatch]`
The Engine module's `entity_get_*`/`entity_set_*` natives (engine.inc) are keyed by an `EV_*`
constant (engine_const.inc) whose prefix names the field's real storage type — `EV_INT_*` (36
constants: movetype, solid, effects, flags, team, ...), `EV_FL_*` (39: health, gravity, speed,
armorvalue, maxspeed, fuser1-4, ...), `EV_VEC_*` (23: origin, velocity, angles, mins/maxs, ...),
`EV_ENT_*` (11: owner, aiment, enemy, groundentity, ...), `EV_SZ_*` (13: classname, model,
target, ...), `EV_BYTE_*` (6: controller1-4, blending1-2). Neither the compiler nor the native
itself checks that the constant's family matches the function called — `entity_set_int(id,
EV_FL_gravity, 2)` silently writes an int bit pattern into a field the engine reads back as a
float (same failure mode as 2.4/2.5, just via the Engine module instead of fakemeta/pev). This
is exactly the AMXX scripting-tutorial's own "Advanced Topics" example
(`entity_set_int(player, EV_FL_armorvalue, value)`) — the prefix alone is enough to resolve the
correct native family, so the detector needs no per-constant table, just the 6 prefix->family
pairs. 0 hits (true or false) on both validation corpora — the API is simple enough that real
plugins get it right, but the check is essentially free and catches the copy-paste-wrong-EV_
case (e.g. copying an `EV_FL_` line and changing only the field name, forgetting the field
moved families).
Sources: https://raw.githubusercontent.com/alliedmodders/amxmodx/master/plugins/include/engine.inc ·
https://raw.githubusercontent.com/alliedmodders/amxmodx/master/plugins/include/engine_const.inc ·
https://www.amxmodx.org/doc/source/scripting/advanced.htm (section 8, "Entities")

### 2.5d Hamsandwich ExecuteHam(B) positional param type mismatch `[rules: ham_int_float, ham_float_int]`
Same failure class as 2.5b (`engfunc`), same root cause: `native ExecuteHam(Ham:function, this,
any:...)` is fully variadic (hamsandwich.inc), so amxxpc cannot type-check its arguments either.
Every `Ham_*` forward's real parameter list is documented as a "Forward params:" comment on its
enum member in ham_const.inc (~470 members total). Most are specific to other mods (TFC/NS/
SC/ESF/DOD/TS) and irrelevant to CS/ZP scripting, so the table is deliberately small and
curated to the handful actually seen in this domain: `Ham_TakeDamage` (this, idinflictor,
idattacker, Float:damage, damagebits), `Ham_TakeHealth` (this, Float:health, damagebits),
`Ham_TraceAttack` (this, idattacker, Float:damage, Float:direction[3], traceresult,
damagebits), `Ham_Use` (this, idcaller, idactivator, use_type, Float:value),
`Ham_CS_Player_Blind` (this, Float:blindTime, Float:duration, Float:holdTime, alpha),
`Ham_CS_Player_GetAutoaimVector` (this, Float:delta, Float:output[3] byref). Checked against
both `ExecuteHam()` and `ExecuteHamB()` (the "block" variant most ZP code actually uses for
`Ham_TakeDamage`). 0 hits on both validation corpora, including 26 real `ExecuteHamB(Ham_
TakeDamage, ...)` call sites in the 542-file corpus — all correctly typed (`25.0`, `float(dmg)`,
a `Float:`-tagged variable, or `get_pcvar_float(...)`), so this is a safety net rather than a
demonstrated bug source, same posture as 2.5c.
Sources: https://raw.githubusercontent.com/alliedmodders/amxmodx/master/plugins/include/hamsandwich.inc ·
https://raw.githubusercontent.com/alliedmodders/amxmodx/master/plugins/include/ham_const.inc

### 2.5e SetHamParam{Integer,Float}(which, ..) setter/slot mismatch `[rule: set_ham_param_mismatch]`
A different angle on the same Hamsandwich forwards from 2.5d: pre-hook code overrides an
incoming parameter via `SetHamParamFloat(which, ..)`/`SetHamParamInteger(which, ..)`, where
`which` is the 1-indexed position in the *forward's own* declared parameter list (`this` = 1).
Nothing cross-checks that the setter family (Integer vs Float) matches the real type of that
slot, so `SetHamParamInteger(4, 100)` inside a `Ham_TakeDamage` hook (slot 4 = `Float:damage`)
silently corrupts the damage value — same bit-reinterpretation bug as 2.5d, reached through a
different native pair. This check is stronger than 2.5d's: it flags on the setter function
chosen, not on whether the value happens to look like a literal, so a wrong setter is caught
even when called with a variable or expression. Traced by matching `RegisterHam(Ham_X, "class",
"callback")` registrations against `callback`'s body (reusing `find_function_body_in`, the same
scope-tracing helper `message_hook_scope`/`deathmsg_killer_guard` already use).
**Vector correction found via corpus validation:** a `Float:vec[3]` forward parameter consumes
**three consecutive** `which` slots (one per x/y/z component), not one — `Ham_TraceAttack`'s
`Float:direction[3]` (its 4th forward param) is addressed as which=4,5,6, shifting `traceresult`
to which=7 and `damagebits` to which=8. An initial version of this table treated the vector as
a single opaque slot and misread `SetHamParamFloat(5, direction[1] * resist)` /
`SetHamParamFloat(6, direction[2] * resist)` — real code from
`04-Complementos/zp50_addon_evolution.sma` — as writing into TraceAttack's (nonexistent, in
that numbering) int slots. Fixed with a second, which-expanded table (`HAM_WHICH_PARAM_TYPES`)
kept separate from 2.5d's `ExecuteHam`-args table (where the same vector is one call argument,
not three). 0 hits on both validation corpora after the fix.
Sources: https://raw.githubusercontent.com/alliedmodders/amxmodx/master/plugins/include/hamsandwich.inc ·
real-corpus regression case (`zp50_addon_evolution.sma`)

### 2.5f cstrike.inc int literal in Float parameter `[rule: cs_float_int]`
Same failure class as 2.4, applied to cstrike.inc's single-arg Float setters:
`cs_set_user_lastactivity`, `cs_set_hostage_lastuse`, `cs_set_hostage_nextuse`,
`cs_set_c4_explode_time` all take `(index, Float:value)`. A bare int literal (e.g.
`cs_set_c4_explode_time(id, 10)` instead of `10.0`) is bit-reinterpreted the same way as
`pev_health`. Literal `0`/`-0` is exempt (bit-identical to `0.0`). 0 hits on both corpora — none
of these four natives appear anywhere in the 542-file real-world collection, so this is a purely
preventive, zero-cost rule rather than a demonstrated bug source.
Sources: https://raw.githubusercontent.com/alliedmodders/amxmodx/master/plugins/include/cstrike.inc

### 2.5g fun.inc int literal in Float parameter `[rule: fun_float_int]`
`set_user_maxspeed(index, Float:speed)` / `set_user_gravity(index, Float:gravity)` - same bug
class as 2.4/2.5f, but for two of the most heavily used ZP class-scripting natives (hundreds of
call sites across the 542-file corpus, e.g. `set_user_gravity(id, 1)` instead of `1.0` would
silently set gravity to ~1.4e-45). 0 hits — every real call site sampled uses a `.0` literal,
a `Float:`-tagged variable, or `get_pcvar_float(...)`, so this is a safety net confirmed against
heavy real usage rather than a demonstrated bug source.
Sources: https://raw.githubusercontent.com/alliedmodders/amxmodx/master/plugins/include/fun.inc

### 2.5h amxmodx.inc positional param type mismatch `[rules: amxmodx_int_float, amxmodx_float_int]`
Unlike 2.5b/2.5d (`engfunc`/`ExecuteHam`, both fully variadic `any:...` dispatchers where the
compiler cannot type-check anything), `set_hudmessage`, `set_dhudmessage`, `emit_sound`, and
`change_task` are NORMALLY tagged natives — amxxpc already emits warning 213 for a mismatch
here, same as `set_task`'s interval. zplint duplicates that check ahead of compilation using a
positional type table, same mechanism as `engfunc_int_float`/`engfunc_float_int` but keyed
directly by function name (no dispatcher selector to skip, so table index 0 = the first real
argument): `set_hudmessage(r, g, b, Float:x, Float:y, effects, Float:fxtime, Float:holdtime,
Float:fadeintime, Float:fadeouttime, channel, alpha1, color2[4])`, `set_dhudmessage` (same
first 10 params), `emit_sound(index, channel, sample[], Float:vol, Float:att, flags, pitch)`,
`change_task(id, Float:newTime, outside)`. These are extremely common in ZP HUD/sound code
(hundreds of call sites across the real-world corpus) yet 0 hits — every sampled call site was
already correctly typed.
Sources: https://raw.githubusercontent.com/alliedmodders/amxmodx/master/plugins/include/amxmodx.inc

### 2.6 Unreachable code (warning 225) `[rule: unreachable_code]`
Statements after unconditional return/break/continue. Real case: amxmodx's own amxmisc.inc
had a trailing dead `return 0;` (fixed in issue #782).
Sources: https://github.com/alliedmodders/amxmodx/issues/782

### 2.7 Deprecated symbols (warning 233, AMXX 1.9) `[rule: deprecated_symbols]`
`client_disconnect` → `client_disconnected` (old forward misses aborted connections → state
leaks); `md5/md5_file` → `hash_string/hash_file`; `strbreak` → `argbreak`.
Sources: https://wiki.alliedmods.net/AMX_Mod_X_1.9_API_Changes

### 2.8 Redefining include constants (warning 201) `[rule: define_reserved_const]`
`#define MAX_PLAYERS 32` — already in amxconst.inc (1.8.3+). A different value silently
desynchronizes buffer sizes. Also: MAX_NAME_LENGTH, MAX_STRING_LENGTH, MAX_MOTD_LENGTH,
MAX_IP_LENGTH, MAX_AUTHID_LENGTH.
Sources: https://raw.githubusercontent.com/alliedmodders/amxmodx/master/plugins/include/amxconst.inc

### 2.9 Local shadows global (warning 219) `[rule: global_shadowing]`
`new g_count` inside a function — writes land in the local; "my global never updates".
Sources: sc5-in.scp · https://sampwiki.blast.hk/wiki/Errors_List

### 2.10 Constant conditions (warnings 205/206) `[rule: constant_condition]`
`if (0) { give_reward(id); }` — debugging leftover that dead-codes a feature.
Sources: sc5-in.scp

### 2.11 Others documented, not (yet) implemented
- 202 wrong arg count (needs in-file definition table; natives need include tables)
- 203/204 unused / write-only symbols (dead-code signal)
- 208 Float function used before definition (forces reparse)
- `[rule: mixed_return]` 209 mixed return paths — a bare `return` hands the caller 0. For a
  command/forward that is PLUGIN_CONTINUE; for a Ham or fakemeta hook it is outside the
  documented enum entirely (verified in ham_const.inc/fakemeta_const.inc: HAM_IGNORED and
  FMRES_IGNORED are both **1**, not 0), so the hook neither ignores nor supercedes cleanly.
  Deliberately narrow: only `return` as the leading token of a statement counts. The braceless
  `if (...) return` guard is the single most common line in AMXX and amxxpc already warns on
  it, so counting it here would bury the report — that half stays with the compiler.
  Corpus: 1 hit (`zp50_ap_combo.sma:94`, a `fw_TakeDamage` mixing `HAM_IGNORED` with a bare
  return), 0 in the official plugins.
- 217 loose indentation (mixed tabs/spaces) — cosmetic; users suppress with `#pragma tabsize 0`.

---

## 3. Runtime Errors

### 3.1 Run time error 4: index out of bounds
The most common AMXX runtime error (per official Debugging wiki).
- **[rule: userid_as_index]** `arr[get_user_userid(id)]` — userid is a session counter (500+),
  not a client index. Always a bug.
- **[rule: player_array_32]** `new arr[32]` indexed by `id` (player ids are 1..32; need [33] /
  MAX_PLAYERS+1). Fills up only on a full server — classic "crashes only under load".
- Entity index (create_entity/find_ent_by_class returns up to ~2048) into a [33] player array.
- **[rule: random_num_bound]** `random_num(0, sizeof arr)` / `random_num(0, ArraySize(a))` —
  amxmodx's `random_num(a, b)` bound is **inclusive** (`Returns a random number between a and b
  (inclusive)`), so a bare `sizeof` returns one past the last index. The correct form is
  `sizeof arr - 1`. Detection only fires when the sizeof/ArraySize call is the *whole* second
  argument, so the correct `- 1` form never matches (all 26 corpus sites use it).
Sources: https://wiki.alliedmods.net/Debugging_Plugins_(AMX_Mod_X) ·
https://forums.alliedmods.net/showthread.php?t=150704 ·
https://www.amxmodx.org/api/amxmodx/get_user_userid

### 3.2 Run time error 3: stack error `[rule: pragma_dynamic_stack]`
Default AMX stack/heap = 16KB (4096 cells). Large locals (`new buf[4096]`) exhaust it.
Fix: `#pragma dynamic 32768`, or static/global buffers. Also caused by hook re-entry
recursion (a register_message handler emitting the same message; ExecuteHam of the hooked
Ham inside its own hook).
Sources: http://www.amxmodx.org/doc/source/scripting/debug.htm ·
https://forums.alliedmods.net/archive/index.php/t-318486.html

### 3.2b Hook re-entry recursion `[rules: ham_recursion, message_recursion, kill_in_killed_hook]`
The three concrete shapes of the re-entry noted above, each detected by correlating the
registration with the body of the callback it names:
- `[rule: ham_recursion]` `ExecuteHamB(Ham_X, ...)` inside the function registered as the
  `Ham_X` hook. hamsandwich.inc's own note on ExecuteHamB is "Be very careful about
  recursion": unlike `ExecuteHam`, the B variant re-fires **every** registered hook of that
  function, including the one currently running. Escape hatches (all documented): plain
  `ExecuteHam()`, `SetHamParam*` when the goal is only to change an argument, or
  `Disable/EnableHamForward` around the call — a body using either Ham-forward toggle is
  therefore not flagged. Neither is a hand-rolled re-entry flag (`if (g_Reflecting) return`
  on the way in, `g_Reflecting = true/false` around the call): it bounds the recursion at one
  level, which is what the rule asks for. The flag is matched anywhere in a condition, since
  it is usually folded into a compound early return.
- `[rule: message_recursion]` `message_begin(_, MSG, ...)` inside the `register_message(MSG,
  ...)` handler. `emessage_begin()` exists precisely for this: it sends the message without
  re-triggering AMXX message hooks.
- `[rule: kill_in_killed_hook]` `user_kill()` / `DLLFunc_ClientKill` inside a `Ham_Killed`
  callback — the kill walks the death path again, which fires `Ham_Killed` again.
Real-world reach: 19 `ham_recursion` + 1 `message_recursion` hits in the 542-file corpus,
0 in the official amxmodx plugins.
Sources: https://github.com/alliedmodders/amxmodx/blob/master/plugins/include/hamsandwich.inc ·
https://wiki.alliedmods.net/HamSandwich_General_Usage_(AMX_Mod_X) ·
https://forums.alliedmods.net/archive/index.php/t-208467.html

### 3.2c Direct self-recursion `[rule: self_recursion]`
amxxpc's warning **234** ("recursive function", the last code in `sc5-in.scp`) on an AMX whose
default stack is 4096 cells: every level costs a frame plus all the function's locals, so any
data-driven depth ends in run time error 3. Only *direct* self-calls are detected (a whole-word
match on the function's own name inside its own body, so `Show_Menu` calling `Show_Menu_Next`
is not recursion); mutual recursion would need a call graph.
Corpus: 1 hit (`zp50_addon_level_system.sma:497`, `check_level_up()` re-entering itself once per
level gained), 0 in the official plugins.

### 3.3 Run time error 10: native error
- pev/set_pev/entity_* on stale/unvalidated entity ("[FAKEMETA] Invalid entity") — Think
  hooks and set_task callbacks firing after the entity is gone; guard with `pev_valid()`.
- Player natives on dead/HLTV/unconnected players — `get_players()` without "a"/"h" flags
  feeding set_user_health etc.
- ZP50 natives validate and log "[ZP] Invalid Player (%d)" (see §6).
Sources: https://www.amxmodx.org/api/fakemeta/pev · https://www.amxmodx.org/api/amxmodx/get_players ·
https://amxx.pl/topic/148293-fakemeta-invalid-entity/

### 3.4 Run time error 11: divide by zero `[rule: div_by_runtime]`
`x / get_playersnum()` on empty server; `/ get_pcvar_num(p)` when admin sets cvar 0.
Sources: https://github.com/alliedmodders/amxmodx/blob/master/amxmodx/debugger.cpp ·
https://forums.alliedmods.net/showthread.php?t=190020

### 3.5 Infinite loop / server freeze `[rule: find_ent_no_advance]`
`while ((ent = find_ent_by_class(-1, "cls")))` — passing a constant start index returns the
same entity forever; GoldSrc has no watchdog, the server hard-freezes at 100% CPU. The start
argument must be the previously found entity.
Sources: https://forums.alliedmods.net/showthread.php?t=77761 ·
https://www.amxmodx.org/api/engine/__functions

### 3.6 DeathMsg killer id can be 0 `[rule: deathmsg_killer_guard]`
"KillerID would be 0 if a player died from fall/acid/radiation" — `read_data(1)` into
`g_kills[killer]++` or get_user_name without a zero/connected check → wrong behavior or
error 4.
Sources: https://wiki.alliedmods.net/Half-Life_1_Game_Events

### 3.7 Format-string injection `[rule: format_injection]`
`client_print(0, print_chat, said)` where `said` is user text: any `%` in a nickname or chat
becomes a format specifier (crash/garbage; amxmodx changelog records format crash fixes).
Always pin a literal: `client_print(0, print_chat, "%s", said)`.
Sources: https://www.amxmodx.org/api/amxmodx/client_print ·
https://github.com/alliedmodders/amxmodx/issues/776

### 3.8 Synchronous remove_entity in a damage hook `[rule: remove_entity_in_damage_hook]`
`remove_entity(ent)` called directly inside a `Ham_TakeDamage` callback frees the edict
mid-`FireBullets`; a multi-pellet weapon (shotgun/multiple hits in the same frame) then
dereferences the freed edict on the next pellet → segfault / server freeze. `is_valid_ent`
at the top does not help — the engine still holds the pointer. Fix: neutralize in-frame
(dying flag + DAMAGE_NO + SOLID_NOT + EF_NODRAW so later pellets no-op) and defer the real
`remove_entity` via `set_task`, or set `pev_flags | FL_KILLME` (engine removes next frame).
Scoped to Ham_TakeDamage only — self-removing pickups in Ham_Touch are the ubiquitous safe
idiom and are intentionally not flagged.
Confirmed in this repo: zp50_atmospheric_headcrabs (shoot headcrab → freeze), and latent in
zp50_extra_headcrab / zp50_class_overlord.

### 3.9 Entities freed or misused while the engine still holds them
- `[rule: remove_entity_in_callback]` `remove_entity(ent)` on the entity whose own engine
  callback (think, touch, spawn, killed, ...) is running frees an edict that the engine still
  dereferences after the callback returns. Set `FL_KILLME`: the engine removes it at the end
  of the frame.
- `[rule: remove_in_ent_loop]` the entity iterators (`find_ent_by_class`,
  `FindEntityByString`, ...) use the entity itself as the cursor of the next search. Removing
  it inside the loop hands a dead edict back to the engine on the next turn. Set `FL_KILLME`.
- `[rule: damage_in_sphere_loop]` `ExecuteHamB(Ham_TakeDamage/Ham_Killed)` inside a
  `FindEntityInSphere` loop: a lethal hit can end the round, other plugins then delete
  entities, and the iterator walks freed memory. Collect the targets first and apply the
  damage after the loop; only the innermost loop counts, so that rewrite is not flagged.
- `[rule: ham_attacker_entity]` the game DLL casts the attacker of `Ham_TakeDamage` /
  `Ham_Killed` to a player on the death path. An entity there makes it read player fields out
  of non-player memory. Pass the owning player, or 0 for the world, and keep the entity as
  the inflictor.
- `[rule: tr2_missing_byref]` `get_tr2(h, TR_flFraction)` (also `TR_vecEndPos`,
  `TR_vecPlaneNormal`, `TR_flPlaneDist`) without the third argument. Fakemeta reads
  `params[3]` without checking the count (`set_tr2` does check), takes whatever follows the
  parameter array as an address and writes to it: segfault in `get_tr2`. Pass a variable:
  `get_tr2(h, TR_flFraction, fraction)`.

---

## 4. Engine / HLDS Pitfalls

### 4.1 Precache
- 512-entry hard limit per table (models, sounds): over it → fatal
  "Host_Error: PF_precache_model_I: ... over the 512 limit" at map start.
  `[rule: precache_in_loop]` flags precache_* inside loops (config-driven lists).
- `.mp3` cannot go through precache_sound/emit_sound — precache_generic + 
  `client_cmd "mp3 play"` only. `[rule: precache_mp3]`
- Paths are relative to `sound/`: `precache_sound("sound/x.wav")` looks up sound/sound/x.wav
  and never plays. (precache_generic DOES need the `sound/` prefix — opposite convention.)
  `[rule: sound_prefix]`
- Model set via entity_set_model/EngFunc_SetModel/pev_model with a literal path never
  precached in the file → fatal "SV_ModelIndex: model not precached". `[rule: model_not_precached]`
Sources: https://github.com/dreamstalker/rehlds/issues/633 ·
https://www.amxmodx.org/api/amxmodx/precache_sound · https://forums.alliedmods.net/showthread.php?t=343221

### 4.1b `set_pev(id, pev_velocity, ...)` overwrite `[rule: velocity_overwrite_no_add]`
`pev_velocity` is the player's whole velocity vector; `set_pev` (fakemeta) replaces it outright,
it does not add to it. A knockback/dash/speed-boost ability that writes a fresh vector without
first reading the existing `pev_velocity` silently erases fall damage and jump/bhop momentum —
production incident: characters stuck to the ground or lost bhop chains mid-air after using the
ability. Fix: `pev(id, pev_velocity, v)` first and add the boost (`v[i] += ...`, `xs_vec_add`),
or use `velocity_by_aim`.
Sources: https://www.amxmodx.org/api/amxmodx/set_pev · https://www.amxmodx.org/api/amxmodx/pev

### 4.1c Command injection via `client_cmd`/`server_cmd` `[rule: cmd_injection_read_argv]`
`read_argv`/`read_args` copy the raw client-supplied command line. Forwarding that buffer
straight into `client_cmd`, `engclient_cmd`, or `server_cmd` re-executes it as a console command
line: a player can chain `;` (or another command) into the argument and have it run with server
or client privilege — the AMXX `client_cmd` reference explicitly warns against passing
unsanitized input to it. Fix: validate/allowlist the argument, or build the executed command with
`format()`/a literal instead of forwarding the raw client text.
Sources: https://www.amxmodx.org/api/amxmodx/client_cmd ·
https://www.amxmodx.org/api/amxmodx/read_argv

### 4.2 Edict pool exhaustion `[rule: entity_leak]`
Fixed pool (~900 default, 2048 max). create_entity per event/kill/frame without a
remove_entity path → accumulates until fatal "ED_Alloc: no free edicts".
Sources: https://www.moddb.com/tutorials/fixing-ed-alloc-no-free-edicts ·
https://forums.alliedmods.net/showthread.php?t=312475

### 4.2b Message argument/field contracts `[rules: msg_arg_index, write_literal_range]`
- **[rule: msg_arg_index]** message arguments are **1-based**. amxmodx/messages.cpp guards
  every accessor with `if (index < 1 || index > m_CurParam)` and raises "Invalid message
  argument %d" (run time error 10), so a literal `get_msg_arg_int(0)` always throws.
- **[rule: write_literal_range]** the HL message protocol writes fixed-width fields, so an
  over-wide literal is silently truncated on the wire: `write_byte(300)` arrives as 44.
  Ranges: byte `-128..255` (negative flag-style values like `-1` are the usual 0xFF idiom and
  stay legal), char `-128..127`, short `-32768..32767`. Only literals are checked — an
  expression's range is not knowable here.
Sources: https://github.com/alliedmodders/amxmodx/blob/master/amxmodx/messages.cpp ·
https://www.amxmodx.org/api/messages · https://www.amxmodx.org/api/message_const

### 4.3 Network overflow `[rule: te_reliable]`
SVC_TEMPENTITY belongs on the unreliable datagram (MSG_BROADCAST/MSG_PVS/MSG_ONE_UNRELIABLE).
MSG_ALL/MSG_ONE force the reliable channel; per-frame/per-hit emission overflows the 4KB
netchan → "Reliable channel overflowed", players kicked.
Sources: https://forums.alliedmods.net/showthread.php?t=331372 · https://www.amxmodx.org/api/message_const

### 4.4 GoldSrc client command filter `[rule: mp3_loading_path]`
The client stufftext filter rejects commands containing the substring "loading" —
`client_cmd(id, "mp3 play sound/x/loading/1.mp3")` → "Server tried to send invalid command"
on every client. Confirmed: amxmodx issue #818.
Sources: https://github.com/alliedmodders/amxmodx/issues/818

### 4.5 String hunk exhaustion (EngFunc_AllocString) `[rule: allocstring_hotpath]`
Allocates from the map hunk on EVERY call (even identical strings), freed only on map change.
Per-frame use (custom weapon viewmodels in PreThink) → "Hunk_Alloc: failed" crash. Cache the
handle in a static. Scoped to the two contexts where the call is provably repeated — inside a
loop body, or inside a per-frame/per-touch callback (PreThink/PostThink/Think/Touch/
PlayerMove/StartFrame/AddToFullPack) — so the one-shot `plugin_precache` idiom stays clean.
Sources: https://forums.alliedmods.net/archive/index.php/t-299492.html

### 4.6 HUD channels `[rule: hud_channel_range]`
Clients have exactly 4 HUD text channels; set_hudmessage channel must be 1–4 or -1 (auto).
Literal >4 stomps another channel unpredictably.
Sources: https://www.amxmodx.org/api/amxmodx/set_hudmessage

### 4.7 changelevel via server_cmd `[rule: changelevel_cmd]`
Bypasses the server_changelevel forward and Metamod hooks (map-manager plugins never see it),
and an invalid map string errors the server. Use `is_map_valid()` + `change_level()`.
Sources: https://www.amxmodx.org/api/amxmodx/change_level

### 4.8 Forward return contracts
- client_command: PLUGIN_HANDLED stops OTHER plugins' handlers too; amxconst.inc defines
  PLUGIN_HANDLED_MAIN specifically for "stop command, continue plugins". `[rule: client_command_handled]`
- **[rule: say_hook_handled]** say/say_team hooks ending in unconditional PLUGIN_HANDLED eat
  all server chat (and starve every other plugin's say hook). Only flagged when *every* exit
  of the handler is `return PLUGIN_HANDLED` at the function's own brace level — the official
  `adminchat.sma` shape (guards returning PLUGIN_CONTINUE, PLUGIN_HANDLED only once the
  handler really consumed the message) is correct and stays quiet.
- Fakemeta register_forward callbacks must return FMRES_*; fall-off returns 0 (invalid).
  **Deliberately not a rule**: a first implementation flagged 162 of the corpus's 611
  register_forward sites, overwhelmingly `*_Post` callbacks whose return value the module
  ignores, and a 0 is treated as "ignored" in practice rather than crashing. Left documented
  until someone establishes an observable consequence worth an entry in a report.
Sources: https://github.com/alliedmodders/amxmodx/blob/master/plugins/include/amxconst.inc ·
https://wiki.alliedmods.net/FakeMeta_General_Usage_(AMX_Mod_X)

### 4.9 client_connect is too early `[rule: client_connect_actions]`
Official docs: "called too early to do anything that directly affects the client."
client_print/set_user_*/show_menu there silently no-op or throw error 10. Use
client_putinserver.
Sources: https://www.amxmodx.org/api/amxmodx/client_connect

### 4.10 geoip_code2/3 one-cell buffer overflow `[rule: geoip_code_overflow]`
geoip.inc documents that the (non-`_ex`) `geoip_code2`/`geoip_code3` natives overflow their
result buffer by one cell on an unknown IP — a native-implementation defect, not a caller
mistake, but one with a trivial fix: use `geoip_code2_ex`/`geoip_code3_ex` instead. Extremely
low real-world reach (only 1 call site in the 542-file corpus, already using the safe `_ex`
form), but the check is a single regex line, so the cost is effectively zero.
Sources: https://raw.githubusercontent.com/alliedmodders/amxmodx/master/plugins/include/geoip.inc

### 4.11 Dynamic handle ownership (cellarray / celltrie / datapack)
cellarray.inc and celltrie.inc state the contract explicitly: "the plugin is responsible for
freeing all handles it acquires ... failing to free them results in the plugin AND AMXX
leaking memory". AMXX does not garbage-collect these; they live until the plugin unloads.
- **[rule: handle_leak]** a handle constructor assigned to a **local** (`new h = ...`) that
  the function never frees. Every call leaks a whole container. The family table now covers
  every constructor whose own doc comment says the handle must be freed:
  `ArrayCreate/ArrayClone → ArrayDestroy`, `TrieCreate → TrieDestroy`,
  `TrieSnapshotCreate → TrieSnapshotDestroy`, `TrieIterCreate → TrieIterDestroy`,
  `CreateDataPack → DestroyDataPack`, `CreateStack → DestroyStack`,
  `CreateHamItemInfo → FreeHamItemInfo`, `CreateMultiForward/CreateOneForward → DestroyForward`,
  `create_tr2 → free_tr2`, `create_kvd → free_kvd`,
  `SQL_MakeDbTuple/SQL_MakeStdTuple/SQL_Connect → SQL_FreeHandle`,
  `dbi_connect → dbi_close`, `dbi_query → dbi_free_result`,
  `nvault_open → nvault_close`, `regex_compile/regex_compile_ex → regex_free`,
  `socket_open → socket_close`, `SMC_CreateParser → SMC_DestroyParser`,
  `INI_CreateParser → INI_DestroyParser`, `json_parse → json_free`.
  Globals (brace depth 0) are deliberately excluded - a handle created once in
  `plugin_init`/`plugin_precache` and kept for the plugin's lifetime is the intended pattern
  (the official imessage/mapchooser/plmenu plugins all do it). Ownership hand-off is excluded
  too: `return h`, or `h` passed as a non-first argument to another call (stored elsewhere).
  Confirmed against the official testsuite: `sorttest.sma` (3 sites) and `arraytest.sma` leak
  exactly this way; `sqlxtest.sma` deliberately leaks both a tuple and a connection in its
  `SqlxTest_Bad` fixture.
- **[rule: handle_use_after_destroy]** touching a handle after the matching destructor
  (`ArrayDestroy`, `TrieDestroy`, `TrieSnapshotDestroy`, `TrieIterDestroy`,
  `DestroyDataPack`, `DestroyStack`, `FreeHamItemInfo`, `DestroyForward`, `free_tr2`,
  `free_kvd`, `SQL_FreeHandle`, `dbi_close`, `dbi_free_result`, `nvault_close`,
  `regex_free`, `socket_close`, `SMC_DestroyParser`, `INI_DestroyParser`, `json_free`,
  `menu_destroy`, `fclose`) freed it → the native runs on
  handle 0 (run time error 10). ArrayDestroy's doc notes it even zeroes the variable by
  reference "to aid in preventing accidental usage after destroy". Restricted to
  straight-line code (same brace depth, no intervening `return`/`case`/`else`/reassignment):
  the ubiquitous `if (item == MENU_EXIT) { menu_destroy(menu); return }` guard destroys on a
  branch that never reaches the later use, and must not be flagged.
Sources: https://www.amxmodx.org/api/cellarray/ArrayCreate ·
https://www.amxmodx.org/api/cellarray/ArrayDestroy · https://www.amxmodx.org/api/celltrie/__raw ·
https://www.amxmodx.org/api/amxmodx/plugin_end

### 4.12 Repeating task outliving its player `[rule: task_no_remove]`
`set_task(..., id, ..., "b")` keyed by a player index keeps firing after that player leaves:
the callback then runs player natives on an empty slot (run time error 10) or, worse, on the
next client to take the slot. `remove_task(id)` in `client_disconnected` is the fix.
Kept FP-safe by only flagging files that contain **no `remove_task()` at all** and whose task
id argument names a player (id/player/victim/attacker/index/user/client).
Sources: https://www.amxmodx.org/api/amxmodx/set_task ·
https://www.amxmodx.org/api/amxmodx/remove_task ·
https://wiki.alliedmods.net/Advanced_Scripting_(AMX_Mod_X)

---

## 5. Performance (documented anti-patterns, Optimizing Plugins wiki)

- `[rule: strlen_in_loop]` strlen() in for-condition → recomputed every iteration, O(n²).
- `[rule: get_cvar_hotpath]` get_cvar_num/float/string outside init — string hash lookup per
  call; pcvar access is "dozens of times faster". Cache register_cvar() handle, use get_pcvar_*.
- `[rule: buffer_in_loop]` `new buf[N]` inside a loop body — re-zeroed every iteration
  ("32 players → resize and zero over 1K of memory 32 times").
- `[rule: read_file_loop]` read_file/write_file are O(n²) for consecutive I/O (reopen + rescan
  per call); fopen/fgets/fclose are O(n).
- Repeated pure native call in if/else-if chain (compiler never caches native results).
- Same hardcoded string literal duplicated — compiler does not dedup literals in DATA.
- `[rule: cs_model_hotpath]` cs_set_user_model per frame is redundant (module re-applies
  automatically) and legacy userinfo-based model change per frame historically caused svc_bad
  kicks. Scoped like allocstring_hotpath: inside a loop, or inside a per-frame/per-touch
  callback.
Sources: https://wiki.alliedmods.net/Optimizing_Plugins_(AMX_Mod_X_Scripting) ·
https://www.amxmodx.org/api/cstrike/cs_set_user_model

---

## 6. ZP 5.0 (zp50) API Contracts

Verified against official zp50 sources (zp50_core.sma, zp50_items.sma, item/class/gamemode
plugins, includes) and the 5.0.8a changelog.

### 6.1 Player validity — "[ZP] Invalid Player (%d)"
Every player-taking zp50 native validates is_user_connected (infect/cure also is_user_alive)
and raises AMX_ERR_NATIVE (run time error 10) on failure. Official changelog 5.0.8a records
exactly this bug class: "Fixed run time error '[ZP] Invalid Player' (Extra item: Infection
Bomb)" — fixed by adding `is_user_alive(victim)` guards before zp_core_infect in delayed
callbacks. Delayed contexts (set_task, DeathMsg, disconnect) are the classic offenders.
Also: zp_core_infect on an already-zombie → "[ZP] Player already infected"; zp_core_cure on
a non-zombie → "[ZP] Player not infected". (zplint rules: zp_infect_cure_guard,
zp_force_no_guard, existing; extended native list includes zp_ammopacks_get/set.)
Sources: zp50_core.sma + zp50_changelog.txt (5.0.8a) via
https://raw.githubusercontent.com/evandrocoan/MultiModServer/master/plugins/addons/amxmodx/scripting/zp50_core.sma ·
https://raw.githubusercontent.com/Sh1ft0x0EF/Zombie-Plague-Mod/5.0.8a/zp50_changelog.txt

### 6.2 Forward `attacker` can be 0 `[rule: zp_fw_attacker_guard]`
zp50_core.inc: zp_fw_core_infect(id, attacker) / zp_fw_core_cure(id, attacker) —
"attacker index (0 if not available)". First zombie of the round, admin and console
infections all deliver attacker=0. Reward plugins calling zp_ammopacks_set(attacker, ...)
without a guard error every round start.
Sources: https://github.com/CSnajper/zm_exp_scripting/blob/master/include/zp50_core.inc

### 6.3 Registration must happen in plugin_precache `[rule: zp_class_in_init — extended]`
All official content plugins register in plugin_precache(): zp_class_zombie_register(+_model/
_claw/_kb), zp_class_human_register(+_model), zp_gamemodes_register, zp_gamemodes_set_default.
Model registration precaches immediately → calling from plugin_init is late-precache (fatal).
Late class/gamemode registration also breaks the core's settings-file pass.
Sources: zp50_class_zombie_leech.sma · zp50_gamemode_infection.sma (official sources)

### 6.4 Registration ids must be stored `[rule: zp50_register_return]`
zp_items_register / zp_class_*_register / zp_gamemodes_register return the id that is the
ONLY handle for filtering later forwards (or ZP_INVALID_* = -1). Discarding it → the
"handler reacts to every item" bug.
Sources: zp50_items_const.inc · zp50_class_zombie.inc

### 6.5 select_pre forwards take max across ALL plugins `[rule: zp_select_pre_filter]`
zp50_items.sma: `if (g_ForwardResult >= ZP_ITEM_DONT_SHOW)` — the HIGHEST return across all
subplugins wins for EVERY item. A handler returning ZP_ITEM_NOT_AVAILABLE/DONT_SHOW without
first checking `itemid != g_ItemID` blocks/hides every item server-wide (the classic
"[ZP] No extra items are currently available" complaint). Official pattern (infection bomb):
`if (itemid != g_ItemID) return ZP_ITEM_AVAILABLE;` as the first line. Analogous for
zp_fw_class_*_select_pre and zp_fw_gamemodes_choose_pre.
Also `[rule: zp_select_pre_return]`: these forwards use ZP_ITEM_*/ZP_CLASS_* constants —
returning PLUGIN_HANDLED (=1) accidentally means NOT_AVAILABLE; conversely
zp_fw_core_infect_pre/cure_pre/gamemodes_choose_pre are blocked with PLUGIN_HANDLED, not ZP_*.
Sources: zp50_items.sma · zp50_item_infection_bomb.sma · zp50_items_const.inc

### 6.6 Other zp50 contracts (documented, lower priority)
- zp_fw_core_last_zombie also fires for the FIRST zombie (include doc) — last-zombie buffs
  need zp_core_is_first_zombie/zombie_count checks. **Evaluated, not implemented:** the real
  corpus's own last-zombie handlers never call `zp_core_is_first_zombie` — they guard with
  their own round-state flags instead (`zp50_infection_narrator.sma`/`zp50_operator_voice.sma`:
  `if (!g_RoundStarted || !g_HadMultipleZombies || g_LastZombieDone) return`), which is
  correct but invisible to a native-name search. A rule that only checks for the specific
  native call would 100% false-positive on every correctly-guarded real handler; this needs
  general "is there any early-return guard at all" detection, which regex can't tell apart
  from "no guard, buffs applied to the first zombie too" without false negatives either way.
- **[rule: zp_infect_pre_handled]** Unconditional PLUGIN_HANDLED in zp_fw_core_infect_pre
  (or `_cure_pre`) deadlocks round start (first zombie can never be made). "Unconditional"
  means *every* exit of the handler returns PLUGIN_HANDLED: a nested `if (...) return
  PLUGIN_HANDLED` guard with a PLUGIN_CONTINUE path is the correct, common shape.
- `[rule: zp_menu_text_add_outside_select_pre]` zp_*_menu_text_add only meaningful inside the
  matching select_pre forward (`zp_class_zombie_menu_text_add`/`zp_fw_class_zombie_select_pre`,
  `zp_class_human_menu_text_add`/`zp_fw_class_human_select_pre`,
  `zp_items_menu_text_add`/`zp_fw_items_select_pre` — confirmed 1:1 by the doc comment "Use this
  on the class/item select pre forward" on each native in zp50_class_zombie.inc/
  zp50_class_human.inc/zp50_items.inc). Called from anywhere else it is a silent no-op: the menu
  entry it appends to only exists while AMXX is building it during that specific forward call.
- Mixing ZP 4.3 API (`#include <zombieplague>`, zp_get_user_zombie, zp_register_extra_item)
  with zp50 includes → "missing natives" load failure without the compat addon. `[rule: zp43_mixing]`
- Query natives (zp_*_get_id/get_count) in plugin_init → "Invalid Array Handle" from plugin
  load order (fixed class of bugs in ZP 5.0.6 changelog); use plugin_cfg or forwards.
  `[rule: zp50_get_in_init]`
- `[rule: zp_maxhealth_arg_order]` zp_class_zombie_get_max_health(id, classid) and
  zp_class_human_get_max_health(id, classid) take PLAYER first (confirmed in
  zp50_class_zombie.inc/zp50_class_human.inc's `native` decls) — swapping to (classid, id)
  still compiles (both are plain cells) but silently reads the wrong table row/"[ZP] Invalid
  Player". Name-based heuristic: flags a call whose first argument's identifier contains "class".
- Infecting the last human instead of killing him stalls round end (official infection bomb
  special-cases `zp_core_get_human_count() == 1` → Ham_Killed).
Sources: zp50_core.inc · zp50_changelog.txt · zp50_item_infection_bomb.sma ·
https://forums.alliedmods.net/archive/index.php/t-214127.html

---

### 7.0 `sizeof` as a max-chars length `[rule: sizeof_string_len]`
string.inc's global note: "all string functions which take in a writable buffer and maximum
length should NOT have the null terminator INCLUDED in the length. This means that this is
valid: `copy(string, charsmax(string), ...)`". amxmodx/string.cpp's `set_amxstring` implements
exactly that — `while (max-- && *source) *dest++ = ...; *dest = 0;` — so `max = N` writes
**N+1 cells**. `get_user_name(id, name, sizeof(name))` on `new name[32]` therefore writes
`name[32]`, one cell past the array.
Detection is deliberately narrow, driven by a curated `(native, buffer arg, length arg)` table:
the sizeof must measure **the very buffer of that same call**. A sizeof of another array (a row
count, a table length) is not a length bug, and the cell-count natives (`ArrayGetArray`,
`get_array`, …) are absent from the table because `sizeof` is the *correct* form for them.
Auto-fixable: the rewrite to `charsmax(buf)` is applied by `zplint fix` when the sizeof text
occurs once on the line. Reported as a **warning**: 1240 sites in the 542-file corpus (legacy
style), 0 in the official plugins.
**Not** auto-fixable when the buffer is an unsized parameter (`stock f(id, name[])`): Pawn has no
size for it, `sizeof name` is 0 and `charsmax(name)` would hand the native a length of -1. The
function needs the length as one more parameter, which only the author can add. `buffer_size`
follows the same rule.
Sources: https://github.com/alliedmodders/amxmodx/blob/master/plugins/include/string.inc ·
https://github.com/alliedmodders/amxmodx/blob/master/amxmodx/string.cpp

### 7.0b Entity-keyed tasks `[rule: task_entity_not_validated]`
Companion to §3.3: a `set_task` whose task id is an **entity** fires later, and by then
remove_entity / a round restart / another plugin may have freed the edict. A callback that
touches entity fields (`pev`, `set_pev`, `entity_get_*`, `ExecuteHam*`) without any
`pev_valid`/`is_valid_ent` check hits "[FAKEMETA] Invalid entity" (run time error 10).
Player-keyed tasks are out of scope here — §3.3/§6.1 cover the player-validity side.
0 hits on both corpora: every entity task in the corpus already guards with `pev_valid`, which
is precisely the idiom the rule asks for. The guard is resolved one level deep — plugins wrap
it in a local helper (`bool:Valid(ent) { return ent > 0 && pev_valid(ent) }`) and a caller of
such a helper counts as guarded, otherwise the rule fires on correct code.

---

## 7. Correctness idioms (string API)

- `[rule: contain_truthy]` contain()/containi() return position or **-1 on miss** —
  `if (contain(msg, "x"))` treats not-found as true and found-at-0 as false. Compare `!= -1`.
- `[rule: strcmp_truthy]` strcmp() returns 0 on match — bare `if (strcmp(a,b))` means
  "if different". `!strcmp(...)` is idiomatic (don't flag); suggest equal() or `== 0`.
- `[rule: formatex_self]` formatex() skips copy-back checking — using the output buffer as a
  %s input produces corrupted output; format() handles overlap.
Sources: https://www.amxmodx.org/api/string ·
https://wiki.alliedmods.net/Optimizing_Plugins_(AMX_Mod_X_Scripting)

- `[rule: sql_fieldname_truthy]` sqlx.inc's `SQL_FieldNameToNum(query, name)` returns **-1
  on failure**, but column indices are 0-based, so `if (SQL_FieldNameToNum(query, "id"))`
  misreads a valid match on column 0 as failure — same truthy-return-value bug class as
  `contain_truthy`/`strcmp_truthy` above, found while checking sqlx.inc for the Float/int
  mismatch class (that file has none — all-string/handle natives). 5 real call sites in the
  542-file corpus (`admin.sma`, `mysql.inc`) all assign the result to a variable first
  (`new qcolAuth = SQL_FieldNameToNum(...)`) rather than testing it bare, so 0 hits — a
  preventive rule for the one idiom that would actually be wrong, not a demonstrated bug source.
Sources: https://raw.githubusercontent.com/alliedmodders/amxmodx/master/plugins/include/sqlx.inc

- `[rule: zp_id_get_truthy]` same bug class again: `zp_items_get_id`/`zp_class_zombie_get_id`/
  `zp_class_human_get_id`/`zp_gamemodes_get_id` return `ZP_INVALID_ITEM`/`ZP_INVALID_ZOMBIE_CLASS`/
  `ZP_INVALID_HUMAN_CLASS`/`ZP_INVALID_GAME_MODE` on failure — all four `#define`d to `-1` in
  their respective `*_const.inc` (confirmed by reading the const files directly), which is
  **truthy** in Pawn, while the valid id `0` (the first registered item/class/mode) is falsy.
  A bare `if (zp_items_get_id(name))` therefore misreads id `0` as failure and, worse, would
  treat -1 (real failure) as success too — same shape as `func_id_truthy`, mirrored onto the
  same assign-then-check-bare idiom. 0 hits on both corpora: all 89 real call sites in
  `meus_plugins_organizados` assign the result to a variable first and none test it bare within
  the same function — a preventive rule, not a demonstrated bug source.
Sources: zp50_items_const.inc · zp50_class_zombie_const.inc · zp50_class_human_const.inc ·
zp50_gamemodes_const.inc (all four bundled in the zplague-addons corpus)

- `[rule: func_id_truthy]` amxmodx.inc's `get_func_id()`/`get_xvar_id()` return **-1 on
  failure**, but their docs explicitly state valid ids are `>=0` — id 0 is real and falsy, same
  bug class as the two rules above. Checks both the direct-call form (`if (get_xvar_id(..))`)
  and the far more common real idiom, an intermediate variable tested a line or two later
  (`new x = get_xvar_id(name); if (x) ...`), traced via `enclosing_body()` the same way
  `zp_fw_attacker_guard`/`zp_select_pre_filter` already trace variable usage across a function.
  **Confirmed as a real, live bug, not just a theoretical risk:** `plmenu.sma` — bundled with
  the official `alliedmodders/amxmodx` distribution itself (present under `plugins/`, `plugins/
  dod/`, `plugins/ns/`, `plugins/tfc/` — 4 copies, all identical) and separately present in the
  542-file real-world ZP corpus — contains exactly this bug at `new x = get_xvar_id("g_temp
  Bans"); if (x)`. Severity is `warning` (matching its sibling truthy rules), which is also why
  this was initially miscategorized as `error` and technically broke the "0 errors on official
  plugins" baseline gate until fixed — a good reminder to add every new rule to both the
  detector table and `WARNING_RULES` in the same change when it belongs there.
Sources: https://raw.githubusercontent.com/alliedmodders/amxmodx/master/plugins/include/amxmodx.inc ·
real-corpus + official-bundled-plugin regression case (`plmenu.sma`)

---

## 8. Full API signature coverage (`src/api.rs`, `src/api_check.rs`)

Every rule above targets a hand-picked native. Section 8 covers the API **exhaustively**
instead: `src/api.rs` is generated from the 66 bundled `plugins/include/*.inc` files of
`alliedmodders/amxmodx` — the same declarations that back https://www.amxmodx.org/api —
giving 1631 symbols (1209 natives, 354 stocks, 68 forwards) plus 3194 named constants
(`#define`s + enum members, 57 of them under a checkable enum tag). 1467 functions are callable
with at least one required argument. A reachability test (call every one of those 1467 with
zero arguments; every one must raise `api_arity`) confirms 1467/1467 resolve, i.e. **100%
of the documented API surface is checked**, not a curated subset.

Regenerate with `node scripts/genapi.mjs <path-to>/plugins/include src/api.rs`. The script
is a dev-time tool only — the shipped binary stays pure Rust with the table compiled in.

Parsing notes learned while writing the generator (all cost real bugs):
- A variadic tail is written `...` **or tagged** (`any:...`, `Float:...`). Treating `any:...`
  as an ordinary parameter caps `max_args` and mass-false-positives every format-style native
  (`client_print`, `format`, `engfunc`, `set_pev`, `ExecuteHamB`).
- Default values make a parameter optional, so `min_args` != `params.len()`; the `=` must be
  found at paren/bracket/brace depth 0 (default array values like `= {0.0, 0.0}` contain commas).
- `stock Float:xs__TaskInterval = 0.0;` is a global variable, not a function — a `stock` line
  is only a declaration when a `(` precedes any top-level `=`.
- By-reference parameters (`&ping`, `&Float:out`) exist on 100 parameters; a literal there is
  always a compile error.

Rules built on the table:
- `[rule: api_arity]` argument count outside `[min_args, max_args]`. Compile error 202/092.
- `[rule: api_tag_int_arg]` int literal into a `Float:` parameter (warning 213); the cell is
  bit-reinterpreted as a denormal (~1e-43). Literal `0` is exempt **by zplint's choice**, because
  its bit pattern *is* `0.0`, so the code is harmless.
  **The compiler does not agree**: `matchtag()` (`sc3.c`) compares tags only — there is no
  literal-zero exemption anywhere in `matchtag`/`checktag`/`callfunction`, so `set_task(0, "x")`
  really does warn 213 in amxxpc. This is a deliberate leniency to avoid flagging harmless code,
  not a description of compiler behaviour. Verified while porting the tag system; see
  `docs/DIVERGENCES.md`.
- `[rule: api_tag_float_arg]` float literal into a cell parameter; `1.0` reads as 1065353216.
  **Confirmed true positive in the real corpus:** `zp50_parachute.sma:281` calls
  `velocity_by_aim(id, 1.0, aim)` where `speed` is an int cell.
- `[rule: api_byref_literal]` literal passed to an `&` parameter — it cannot receive the output.
- `[rule: api_deprecated]` (warning) native carrying a `#pragma deprecated`, reported with the
  documented replacement (13 in the table, e.g. `geoip_country` → `geoip_country_ex`).
- `[rule: api_missing_include]` native used without the `#include` that declares it, resolved
  through a generated transitive include closure (`amxmodx` alone pulls in 26 includes, which
  is why a naive check would be wrong).
- `[rule: api_unknown_native]` unknown symbol within edit distance 1 **or one transposition**
  of a real native (`get_user_nmae` → `get_user_name`); transposition matters because it is the
  most common typo shape and is distance 2 under plain Levenshtein.

Constant-level rules (source also gives every `#define` and enum member — 3194 constants,
57 of them grouped under a checkable enum tag):
- `[rule: api_forward_signature]` a `public` implementing a known forward that declares MORE
  parameters than the forward passes; the surplus params read uninitialised stack. AMXX allows
  a public to declare *fewer* params (it just does not receive them), so only the "more" case
  is a bug. Uses the 68 forwards already in the table.
- `[rule: api_enum_constant]` a named constant from the wrong enumeration passed to a tagged
  parameter — e.g. a `CsTeams:` constant where `cs_set_user_armor` wants `CsArmorType:`.
  Compiler warning 213 (tag mismatch); only fires on a real constant of a *different* known
  enum, never on variables or untagged values.
- `[rule: api_unknown_const]` a constant-shaped identifier that is one edit (or one transposition)
  away from a real constant **sharing its prefix family** (`CSW_`, `pev_`, `HAM_`, `PLUGIN_`, …),
  e.g. `PLUGIN_CONTNIUE` → `PLUGIN_CONTINUE`. The prefix requirement keeps third-party constants
  from being mistaken for typos.

Precision guards — these are what keep the official-plugin baseline at 0 errors:
- Only calls at brace depth > 0 count, which excludes declarations and definitions.
- Plugin-local `#define`s and top-level definitions shadow the API and suppress all checks for
  that name (legacy plugins routinely wrap or redefine natives).
- If the file `#include`s anything not bundled with AMX Mod X (`<zombieplague>`, …), the
  include-sensitive rules (`api_missing_include`, `api_unknown_native`) back off entirely,
  because a third-party include may declare anything.
- `api_tag_*` stays quiet when a more specific hand-written rule (`set_task_int_interval`,
  `pev_float_int`, `fun_float_int`, …) already fired on the same line, so one defect is
  reported once. Those rules are kept, not replaced: they cover cases the table cannot, such
  as `set_pev`'s third argument, whose type depends on the `pev_*` member selector.

The constant/enum-tag rules (`api_forward_signature`, `api_enum_constant`, `api_unknown_const`)
are deliberately conservative: 0 findings on both the official plugins and the real corpus,
because shipped `.sma` files compiled — a constant typo or wrong-enum arg is a hard compiler
error/warning that would never survive to a released plugin. Like the arity rules they earn
their keep while code is being *written*; each has a fixture proving it fires
(see `src/api_check.rs` tests).

Reality check on "100% validation": full guarantee (every plugin zplint passes compiles, and
vice versa) is unreachable for a heuristic linter — it is the compiler's job (complete parse,
tag system, macro expansion, constant folding, cross-file symbol resolution). What zplint
guarantees is 100% *coverage of the documented API surface* (every native/stock/forward and
every named constant is known and checkable), plus the semantic rules in the other sections.

Validation: 0 errors and 0 `api_*` findings across the 74 official `alliedmodders/amxmodx`
plugins; 4 findings across the 542-file real-world corpus, all true positives. Arity errors are
near-absent in both corpora *by construction* — shipped `.sma` files compiled, and wrong arity
is a hard compile error. These rules earn their keep while code is being written, which is
also why they are errors rather than warnings.
Sources: https://www.amxmodx.org/api ·
https://github.com/alliedmodders/amxmodx/tree/master/plugins/include

---

## 9. Multilingual (%L) notes

Each %L consumes target + key. LANG_PLAYER is for broadcasts (per-player language);
LANG_SERVER on a broadcast forces server language on everyone; missing target shifts all
arguments (garbage/runtime error). (Deferred detector: needs argument counting per format.)
Sources: https://wiki.alliedmods.net/Advanced_Scripting_(AMX_Mod_X)

---

## 10. Contract, lifecycle and tooling rules (Biome-parity batch)

Added after a second research pass over the bundled includes, `amxxpc`'s `sc2.c`/`sc5-in.scp`
and Biome's analyzer model (see `docs/BIOME_PARITY.md`). The theme is the same as Biome's
analyzer: rules should explain the defect, the consequence, and the fix.

### 10.1 Menu handler must block legacy handlers `[rule: menu_handler_handled]`
`newmenus.inc` on `menu_create`: "The handler function should always return PLUGIN_HANDLED to
block any old menu handlers from potentially feeding on the menu, unless that is the desired
functionality." A handler that returns `PLUGIN_CONTINUE` lets a legacy `show_menu` handler act
on the same key press, so one selection can execute two menu paths. Detection: resolve the
`menu_create` handler name to its body and flag a body with no `PLUGIN_HANDLED` at all.
0 findings on the official plugins; 15 candidate files in the archive corpus.
Sources: https://raw.githubusercontent.com/alliedmodders/amxmodx/master/plugins/include/newmenus.inc ·
https://www.amxmodx.org/api/newmenus/menu_create

### 10.2 `get_user_msgid` inside `plugin_precache` `[rule: get_user_msgid_in_precache]`
`amxmodx.inc`: "On first server start, this function will return 0 if used inside
plugin_precache(). Consider hooking RegUserMsg in order to retrieve the correct message id."
Message id 0 is not a valid client message: `register_message(0, ...)` hooks nothing and
`message_begin(..., 0, ...)` sends an invalid message. Detection is scope-exact: the enclosing
function must be `plugin_precache`. 0 findings on the official plugins; 8 candidates in the
real corpus (all first-start-only bugs, hence warning severity).
Sources: https://raw.githubusercontent.com/alliedmodders/amxmodx/master/plugins/include/amxmodx.inc

### 10.3 Callback registration family is wider than the original regex `[rules: callback_not_defined, registered_callback_public]`
AMXX requires registered callbacks to be `public`, and the string must resolve to a function in
the plugin. The original checks covered `register_clcmd/concmd/srvcmd`, `register_menucmd`,
`register_message`, `register_logevent`, `query_client_cvar`, `register_native`, `menu_create`,
`menu_makecallback` and `set_error_filter`. The missing families are:
`register_event` (2nd argument), `register_forward` (last quoted argument),
`RegisterHam`/`RegisterHamFromEntity`/`RegisterHamPlayer` (3rd argument),
`register_think` (2nd), `register_touch` (3rd), `register_impulse` (2nd) and
`register_logevent` (3rd, which the old 2nd-argument regex never actually matched).
Detection scans comment-stripped lines that still contain string literals, so a commented-out
example is not a registration. Corpus: 15 missing/non-public callbacks in the archive; 0 on the
official plugins after excluding comments.
Sources: https://raw.githubusercontent.com/alliedmodders/amxmodx/master/plugins/include/amxmodx.inc ·
https://raw.githubusercontent.com/alliedmodders/amxmodx/master/plugins/include/hamsandwich.inc ·
https://wiki.alliedmods.net/HamSandwich_General_Usage_(AMX_Mod_X)

### 10.4 Duplicate `#include` `[rule: duplicate_include]`
Include guards make a duplicate a no-op, but it is the visible residue of a bad
organise-includes merge, and it doubles the preprocessor work for that header. Detection
normalises `<amxmodx>` / `"amxmodx.inc"` to the same key. Warning. 0 on the official plugins;
6 files in the real corpus.
Sources: https://wiki.alliedmods.net/Pawn_preprocessor

### 10.5 Unknown `#pragma` (warning 207) `[rule: unknown_pragma]`
`sc2.c` accepts a fixed vocabulary: `align`, `amxlimit`, `codepage`, `compress`, `ctrlchar`,
`defclasslib`, `deprecated`, `dynamic`, `expclass`, `explib`, `library`, `loadlib`, `pack`,
`rational`, `reqlib`, `reqclass`, `semicolon`, `showstackusageinfo`, `tabsize`, `unused`.
Anything else is warning 207 and is ignored, so a typo (`#pragma tabize 4`) silently loses the
setting it was meant to apply. Warning.
Sources: https://github.com/alliedmodders/amxmodx/blob/master/compiler/libpc300/sc2.c ·
https://github.com/alliedmodders/amxmodx/blob/master/compiler/libpc300/sc5-in.scp

### 10.6 `sizeof` on a scalar (warning 223) `[rule: sizeof_scalar]`
`sc5-in.scp` warning 223: "redundant sizeof: argument size is always 1". In Pawn a scalar cell
is one cell, so `sizeof x` is 1; it usually means the author confused a scalar with the array
of the same name, and the resulting buffer/loop bound is wrong. Detection only fires when the
name is a known scalar declaration (`new`/`static`/`const`, no `[`), so array `sizeof` is
never touched. Warning.
Sources: https://github.com/alliedmodders/amxmodx/blob/master/compiler/libpc300/sc5-in.scp

### 10.7 Tooling parity: suppressions, `--only`/`--skip`, `--error-on-warnings`, `--json`, `explain`
Biome's analyzer UX is a large part of why it feels better than a bag of regexes. zplint now
mirrors the parts that matter for a compiler-adjacent linter:
- `// zplint-ignore [rules]`, `// zplint-ignore-next-line [rules]`,
  `// zplint-ignore-file [rules]`, with `-- reason` free text (Biome's `biome-ignore` family).
- `--only RULE` / `--skip RULE` (repeatable/comma-separated) filter every rule, including the
  legacy boolean-field rules, in one final pass.
- `--error-on-warnings` makes CI fail on warnings without changing their severity.
- `--max-diagnostics N` caps terminal output (0 = unlimited).
- `--json` emits a stable machine-readable report for CI/editor bridges.
- `zplint explain <rule>` prints the `docs/KNOWLEDGE.md` entry plus severity, so the rule id in
  a diagnostic is actionable (Biome's `biome explain`).
Sources: https://biomejs.dev/linter/ · https://biomejs.dev/analyzer/suppressions/ ·
https://biomejs.dev/reference/cli/

### 10.8 Cross-mod include aliases `[rule: api_missing_include]`
The generated API table stores one include per native name, but `csstats`, `dodstats`,
`tfcstats` and `tsstats` declare the same `get_user_*stats`/`get_stats*`/`reset_user_wstats`
natives, and `csx`, `dodx`, `tfcx`, `tsx` declare the same `xmod_*` family. Without an alias
table the official `dod/`, `tfc/` and `ts/` plugins were told to add `<csstats>`, which does
not exist on those mods (71 false errors before the fix). `register_statsfwd` is also declared
by `dodx`/`tfcx`/`tsx` only. The alias table is exhaustive for the duplicated names in the
bundled includes, so the check stays exact.
Sources: https://raw.githubusercontent.com/alliedmodders/amxmodx/master/plugins/include/dodstats.inc ·
https://raw.githubusercontent.com/alliedmodders/amxmodx/master/plugins/include/tfcstats.inc ·
https://raw.githubusercontent.com/alliedmodders/amxmodx/master/plugins/include/tsstats.inc

### 10.9 Compiler warnings 203/204/210/212 from the AST `[rules: unused_symbol, write_only_symbol, use_before_init, unintended_bitwise]`
`sc5-in.scp` defines four warnings that a line regex cannot answer correctly because they
depend on scope and on the order of statements:
- **203** `symbol is never used` - a local or global that is declared and never read.
- **204** `symbol is assigned a value that is never used` - written but never read.
- **210** `possible use of symbol before initialization` - a scalar read before its first
  assignment. Pawn does not zero local scalars (arrays are zeroed), so the read is garbage.
- **212** `possibly unintended bitwise operation` - `&`/`|` between two expressions that are
  already boolean, usually a typo for `&&`/`||`.
`src/sema_lint.rs` walks the `zpc_ast::Program` with `zpc_sema::SymbolTable` (203/204) and a
small scope tracker (210/212). Public/stock/native symbols and parameters are exempt, enum
members are READ-exempt, and an uninitialized scalar passed to a by-reference/array parameter
is treated as a write (`get_user_ping(id, ping, loss)`). The conservative trade-off is a false
negative for branch-dependent initialization, never a false positive in the common callback
shape. Official plugins: 0 errors, 13 genuine `use_before_init` warnings (e.g. `admin.sma`'s
`new dots, chars` read in the loop test).
Sources: https://github.com/alliedmodders/amxmodx/blob/master/compiler/libpc300/sc5-in.scp ·
https://www.compuphase.com/pawn/pawnfeatures.htm

### 10.10 SQL injection `[rule: sql_injection]`
`SQL_PrepareQuery` takes a format string and `SQL_ThreadQuery` takes a finished query. AMXX
has no bound parameters, so a `%s` fed from player input must be quoted with
`SQL_QuoteString`/`SQL_QuoteStringFmt`; otherwise a `'` in a name/authid breaks out of the SQL
literal. Detection only fires when the `%s` argument is user-controlled in the same function
(`read_args`, `read_argv`, `get_user_name`, `get_user_authid`), and stays quiet when
`SQL_QuoteString` appears. This keeps the rule off canonical code that formats admin cvars
and DB values. Warning.
Sources: https://raw.githubusercontent.com/alliedmodders/amxmodx/master/plugins/include/sqlx.inc ·
https://www.amxmodx.org/api/sqlx/SQL_QuoteString

### 10.11 `get_players` / `find_player` flag contracts `[rules: get_players_flags, find_player_flags]`
`amxmodx.inc` documents the flag letters:
- `get_players`: `a` excludes dead, `b` excludes alive; `c` excludes bots, `d` excludes humans;
  `e`/`f` match against the fourth (team/name) argument.
- `find_player`: `k` matches by userid, and the doc explicitly says not to combine `k` with
  `a`/`b`/`c` (name/name-substring/authid); `f`/`g` and `h`/`i` are the dead/alive and
  bot/human exclusions.
Contradictory pairs produce an always-empty list or an unreliable match. Detection is limited
to literal flag strings. Warning.
Sources: https://raw.githubusercontent.com/alliedmodders/amxmodx/master/plugins/include/amxmodx.inc ·
https://www.amxmodx.org/api/amxmodx/get_players

### 10.12 `read_data` bounds `[rule: read_data_bounds]`
`read_data` is 1-based. For the events whose argument layout is stable across mods
(`DeathMsg` 3, `Damage` 3, `CurWeapon` 3, `StatusValue` 2, `StatusIcon` 2, `TeamInfo` 2,
`SayText` 4, `TextMsg` 3), an index outside `1..N` reads a non-existent argument. The rule
resolves the `register_event` callback and checks the callback body. Custom/unknown events and
mod-specific layouts (`ScoreInfo` differs on NS) are deliberately absent, so the rule never
guesses. Warning.
Sources: https://raw.githubusercontent.com/alliedmodders/amxmodx/master/plugins/include/amxmodx.inc ·
https://wiki.alliedmods.net/Events_(AMX_Mod_X)

### 10.13 Path-aware handle leak `[rule: resource_leak_on_return]`
`handle_leak` asks "is there a destroy anywhere in the function?". That misses a handle freed
on the normal path but leaked on an early `return`. This rule walks from the constructor to the
first destructor and reports a `return` in between, unless it is the canonical failed-allocation
guard (`if (!h) return`, `if (h == 0)`, `if (h == Empty_Handle)` / `INVALID_HANDLE`) or a SQL
failure fallback. It covers the same constructor table as `handle_leak` (including `fopen`,
whose no-close-at-all case belongs to `fopen_close`). Warning.
Sources: https://www.amxmodx.org/api/file/fopen ·
https://raw.githubusercontent.com/alliedmodders/amxmodx/master/plugins/include/cellarray.inc

### 10.14 Tooling: groups, safe/unsafe fixes, CI, formatter, LSP, reporters
The Biome-parity tooling shipped alongside these rules:
- `--only`/`--skip` accept an id, `all`, `recommended`, or a category
  (`correctness`, `suspicious`, `performance`, `security`, `style`).
- `zplint rules [--json]` lists every documented rule with category, severity and description.
- `FixSafety::{None,Safe,Unsafe}` replaces the boolean fix flag. `zplint fix` applies safe
  fixes; `zplint fix --unsafe-fixes` also applies the ZP `if (x)` narrowing.
- `zplint ci` is read-only and fails on warnings; `--changed [--since REV]` and `--staged`
  select Git files.
- `zplint fmt [--check|--write]` indents from brace depth (including braceless bodies),
  trims trailing whitespace, collapses blank-line runs and sorts a contiguous leading
  `#include` block with `<amxmodx>` first.
- `zplint lsp` speaks JSON-RPC over stdio: diagnostics, hover for AMXX natives/constants,
  suppression quick-fixes and full-document formatting.
- `--reporter default|json|github|sarif|junit` covers terminals and CI systems.
Sources: https://biomejs.dev/reference/cli/ · https://biomejs.dev/analyzer/suppressions/ ·
https://microsoft.github.io/language-server-protocol/

### 10.15 Deferred: `set_pdata_*` offset families
`set_pdata_int/float/...` take a raw HLSDK byte offset whose real type depends on the game
binary and platform; the bundled includes do not ship a verified offset table. A wrong-family
detector would need a curated table per mod (CS 1.6, CZ, HL) and Windows/Linux variants, so it
is deliberately deferred rather than guessed. The existing `entity_ev_type_mismatch` covers
the equivalent `EV_*` family for the Engine module, where the prefix is part of the constant.

---

## 11. Compiler-parity, contract, performance, security and style rules

### 11.1 Duplicate top-level/same-scope symbol (error 021) `[rule: duplicate_global]`
Declaring the same variable, constant, enum, or function twice in the same scope triggers `amxxpc`
error 021 (`symbol already defined: "%s"`), commonly caused by copy-paste or bad merge conflict
resolution. Forward/native prototypes followed by a matching definition are valid in Pawn and
are merged automatically by `zpc_sema::SymbolTable` without error. Error.
Sources: https://github.com/alliedmodders/amxmodx/blob/master/compiler/libpc300/sc5-in.scp ·
https://www.compuphase.com/pawn/pawnfeatures.htm

### 11.2 `sizeof` on a function symbol (error 072) `[rule: sizeof_function]`
`sizeof` measures cell storage of a variable or array. Applying `sizeof` to a function or native
name is illegal in Pawn (`amxxpc` error 072: `"sizeof" operator is invalid on "function" symbols`)
and almost always indicates a name collision or missing variable declaration. Error.
Sources: https://github.com/alliedmodders/amxmodx/blob/master/compiler/libpc300/sc5-in.scp ·
https://github.com/alliedmodders/amxmodx/blob/master/compiler/libpc300/sc3.c

### 11.3 Mixed array and non-array returns (error 079) `[rule: mixed_array_return]`
Pawn requires all `return` paths in a function to return either an array of matching shape or a
scalar. Returning an array or string on one branch and an integer/scalar on another fails
compilation with `amxxpc` error 079 (`inconsistent return types (array & non-array)`). Error.
Sources: https://github.com/alliedmodders/amxmodx/blob/master/compiler/libpc300/sc5-in.scp ·
https://www.compuphase.com/pawn/pawn-lang.pdf

### 11.4 In-file function arity mismatch (warning 202 / error 092) `[rule: in_file_arity]`
`api_arity` validates calls against AMXX bundled includes, while calls to functions defined
inside the same `.sma` file are validated from the parsed signature table (required parameters vs
parameters with defaults vs `...` variadics). Passing too few or too many arguments fails
compilation (`warning 202` / `error 092`). Warning.
Sources: https://github.com/alliedmodders/amxmodx/blob/master/compiler/libpc300/sc5-in.scp ·
https://github.com/alliedmodders/amxmodx/blob/master/compiler/libpc300/sc3.c

### 11.5 Nested block comment (warning 216) `[rule: nested_comment]`
Pawn does not support nested `/* ... */` comments (`amxxpc` warning 216). Writing `/*` inside an
already open block comment causes the first `*/` to terminate the entire comment prematurely,
exposing commented-out code to the compiler or corrupting diagnostics. Detection respects `//*`
line comments, string/char literals, and `#pragma ctrlchar`. Warning.
Sources: https://github.com/alliedmodders/amxmodx/blob/master/compiler/libpc300/sc5-in.scp ·
https://github.com/alliedmodders/amxmodx/blob/master/compiler/libpc300/sc2.c

### 11.6 `SQL_ThreadQuery` callback signature `[rule: sql_thread_signature]`
`sqlx.inc` documents the `SQL_ThreadQuery` handler contract as at most 7 parameters:
`public QueryHandler(failstate, Handle:query, error[], errnum, data[], size, Float:queuetime)`.
AMXX allows omitting trailing parameters, but declaring more than 7 parameters reads uninitialized
AMX stack memory and raises run time error 10. Error.
Sources: https://www.amxmodx.org/api/sqlx/SQL_ThreadQuery ·
https://raw.githubusercontent.com/alliedmodders/amxmodx/master/plugins/include/sqlx.inc

### 11.7 Unchecked local `get_cvar_pointer()` result `[rule: cvar_pointer_null]`
`get_cvar_pointer()` returns `0` when the named cvar does not exist (`cvars.inc`). Passing a `0`
pointer to `get_pcvar_*`, `set_pcvar_*`, `bind_pcvar_*`, or `hook_cvar_change` raises run time
error 10 (`Invalid cvar pointer`). Guard local `get_cvar_pointer()` results against `0` before
dereferencing them. Warning.
Sources: https://www.amxmodx.org/api/cvars/get_cvar_pointer ·
https://raw.githubusercontent.com/alliedmodders/amxmodx/master/plugins/include/cvars.inc

### 11.8 Path traversal with user-controlled file paths `[rule: path_traversal]`
Passing input from `read_argv`, `read_args`, `get_user_name`, or `get_user_authid` directly
(or formatted via `format`/`formatex`/`copy`) into file natives (`fopen`, `read_file`,
`write_file`, `delete_file`, `file_exists`, `rmdir`, `mkdir`, `rename_file`) without rejecting
`..`, `/`, or `\` lets callers read, overwrite, or delete arbitrary files outside the intended
directory. Warning.
Sources: https://www.amxmodx.org/api/file/fopen ·
https://owasp.org/www-community/attacks/Path_Traversal

### 11.9 `ArraySize()` inside a loop condition `[rule: array_size_in_loop]`
Calling `ArraySize(handle)` in a `for` or `while` condition repeats a native boundary call on
every iteration when the loop body does not mutate the dynamic array. Hoist `new count = ArraySize(handle)`
before the loop. Warning.
Sources: https://www.amxmodx.org/api/cellarray/ArraySize ·
https://raw.githubusercontent.com/alliedmodders/amxmodx/master/plugins/include/cellarray.inc

### 11.10 `get_players()` inside a loop `[rule: get_players_in_loop]`
`get_players()` / `get_players_ex()` scan all 32 client slots on each invocation. Calling them
inside a loop multiplies work to O(n * 32) iterations; collect the player array once before the loop.
Warning.
Sources: https://www.amxmodx.org/api/amxmodx/get_players ·
https://raw.githubusercontent.com/alliedmodders/amxmodx/master/plugins/include/amxmodx.inc

### 11.11 Redundant `== true` / `!= false` in conditions `[rule: if_equals_true]`
Comparing a boolean expression directly against `true` or `false` inside `if`/`while`/`for`
adds visual noise without changing semantics. Write `if (cond)` or `if (!cond)` directly.
Stylistic rule (excluded from `recommended`). Warning.
Sources: https://biomejs.dev/linter/rules/no-boolean-literal-for-in ·
https://wiki.alliedmods.net/Pawn_tutorial

### 11.12 Redundant boolean `if/else` return `[rule: boolean_return]`
`if (cond) return true; else return false;` (and the inverted `false`/`true` form) can be written
directly as `return cond;` or `return !(cond);`. Stylistic rule (excluded from `recommended`).
Warning.
Sources: https://biomejs.dev/linter/ ·
https://wiki.alliedmods.net/Pawn_tutorial

### 11.13 Loop condition with `<= sizeof` over an indexed array `[rule: loop_bound_oob]`
`sizeof arr` returns the number of cells in `arr`, so the highest valid index is
`sizeof arr - 1` (equal to `charsmax(arr)` for strings). A loop condition such as
`for (new i = 0; i <= sizeof arr; i++)` that indexes `arr[i]` runs one iteration past
the end and raises run time error 4 (array index out of bounds), or silently corrupts
adjacent memory if bounds checking is off. The AST rule checks `for`, `while` and
`do ... while` conditions (including the swapped `sizeof arr >= i` form) and only
reports when the loop body actually indexes that symbol, so count-only loops that
intentionally run to `sizeof` are not flagged. Error.
Sources: https://www.amxmodx.org/doc/source/scripting/primer.htm (section 2, "Arrays") ·
https://wiki.alliedmods.net/Pawn_tutorial
