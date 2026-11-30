[English](library.md) | **日本語**

# ライブラリ

クレート `oxisat`（ライブラリ名も `oxisat`）は，ソルバー，そのオプションと統計，DIMACS パーサ，モデル検査，DRAT 証明の出力，差し替え可能なコンポーネントを公開しています．依存クレートはありません．

```toml
[dependencies]
oxisat = { git = "https://github.com/akitenkrad/rs-oxisat" }
```

## 変数，リテラル，値

- `Var` は 0 始まりの変数です．`v.pos_lit()` と `v.neg_lit()` がそのリテラルです．
- `Lit` は MiniSat と同じ符号化（`var * 2 + sign`，負のリテラルは `sign == 1`）です．`!l` で否定し，`l.var()` と `l.sign()` で分解します．`Lit::from_dimacs(-3)` と `l.to_dimacs()` で 1 始まりの DIMACS の整数と相互に変換します．
- `LBool` は `True`，`False`，`Undef` のいずれかです（`to_bool()` は `Option<bool>` を返します）．

## 解く

```rust
use oxisat::{LBool, SolveResult, Solver};

let mut s = Solver::new();
let (a, b) = (s.new_var(), s.new_var());
s.add_clause(&[a.pos_lit(), b.pos_lit()]); // a ∨ b
s.add_clause(&[a.neg_lit()]); // ¬a
assert_eq!(s.solve(), SolveResult::Sat);
assert_eq!(s.model()[b.index()], LBool::True);
println!("{} conflicts, {} decisions", s.stats().conflicts, s.stats().decisions);
```

`Solver` の主なメソッド:

| メソッド | |
|---|---|
| `new()`，`with_options(opts)` | MiniSat 2.2 のソルバー（既定のコンポーネント） |
| `with_components(opts)` | 任意のコンポーネントの組み合わせ（後述） |
| `new_var()` | 変数を作る |
| `add_clause(&[Lit])` | 節を加える．節集合が UNSAT と分かった時点で `false` を返す．変数はすべて `new_var` で作ってあること（そうでなければ panic する） |
| `simplify()` | トップレベルの単純化（MiniSat の `simplify`）．UNSAT なら `false` |
| `solve()` | `SolveResult::Sat` か `SolveResult::Unsat`．決定レベル 0 に戻って返るので，節を加えて再び `solve` を呼べる |
| `solve_with(&[Lit])` | 仮定のもとで解く．仮定はこの呼び出しの間だけ成り立たせるリテラル（MiniSat の `solve(assumps)`）．`solve()` は `solve_with(&[])` と同じ |
| `solve_limited(&[Lit])` | 衝突数の予算・伝播数の予算・中断フラグのもとでの `solve_with`．制限で止まったら `None`（MiniSat の `solveLimited`）．[予算つきで解く](#予算つきで解く) を参照 |
| `reset_heuristic()`，`reset_phases()` | 学習節を残したまま，決定ヒューリスティックのスコア，または保存した位相を忘れる（MiniSat には無い）．[独立な問い合わせ](#1-つのソルバーに独立な問い合わせを投げる) を参照 |
| `conflict()` | `solve_with` が仮定のせいで UNSAT を返した後，節集合から導かれる «仮定の否定» からなる節（MiniSat の `conflict`）．それ以外では空 |
| `model()` | 最後に成功した `solve` または `solve_with` の割り当て．変数で添字づけされる |
| `stats()` | `Stats`: 決定，ランダムな決定，伝播，衝突，学習節とそのリテラル，リスタート，削減，削除した学習節，ガベージコレクションの回数（`solve` の呼び出しをまたいで累積する） |
| `okay()` | ソルバーが UNSAT の状態になったら `false` |
| `num_vars()`，`num_clauses()`，`num_learnts()`，`learnt_clauses()` | 各種の数と学習節 |

### 仮定

`solve_with(assumptions)` は，決定ヒューリスティックに問い合わせる前に，仮定を与えられた順に 1 つずつ，それぞれ 1 つの決定レベルで決定します（MiniSat の `solve_`／`search`）．仮定は節集合には加えません．`Sat` を返したとき，モデルはすべての仮定を満たします．仮定のせいで `Unsat` を返したときは，`conflict()` が «仮定の否定» からなる節を持ちます．この節は節集合から導かれ（MiniSat の `analyzeFinal`），節集合はこの節に現れる仮定（全仮定の部分集合．極小とは限らない）と合わせると UNSAT です．このときソルバーは `okay()` のままなので，別の仮定で，あるいは節を加えてから，再び解けます．DRAT 証明に空節は書きません．節集合そのものが UNSAT のときは，`solve()` と同じく `conflict()` は空で，`okay()` は `false` になります．仮定の決定は `stats().decisions` に数えません．

```rust
use oxisat::{SolveResult, Solver};

let mut s = Solver::new();
let (a, b, c) = (s.new_var(), s.new_var(), s.new_var());
s.add_clause(&[a.neg_lit(), b.pos_lit()]); // a → b
assert_eq!(s.solve_with(&[c.pos_lit(), a.pos_lit(), b.neg_lit()]), SolveResult::Unsat);
assert_eq!(s.conflict().len(), 2); // ¬a ∨ b．c は要らない
assert!(s.okay());
assert_eq!(s.solve_with(&[a.pos_lit()]), SolveResult::Sat); // モデルでは b が真
```

### 1 つのソルバーに独立な問い合わせを投げる

MiniSat と同じく，ソルバーは `solve`／`solve_with` の呼び出しをまたいで状態を引き継ぎます．学習節，決定ヒューリスティックのスコア（VSIDS の活性度とその増分），保存した位相（位相保存），節の活性度，乱数生成器です．関連する問い合わせを続けるときは，たいていこれが役に立ちます．しかし *独立な* 問い合わせ（同じ節集合に，互いに関係のない仮定を何度も与える）を続けると，ひどく裏目に出ることがあります．前の問い合わせが残した活性度が次の問い合わせの探索を引っ張り，答えが UNSAT の問い合わせが，新しいソルバーより桁違いに多くの衝突を要することがあります．これは移植の誤りではなく MiniSat の設計に由来する性質で，C++ の MiniSat 2.2 もこのような問い合わせの列で衝突・決定・伝播の回数がまったく同じになります．

対処は 2 つです．

- 問い合わせのたびに，その前に `reset_heuristic()` を呼ぶ．学習節と保存した位相は残り，スコアだけを忘れます．次の探索を新しいソルバーとまったく同じにしたいときに限り，`reset_phases()` も呼びます．
- 問い合わせごとに新しいソルバーを作る．

この種の負荷の一例（1 つの仮定を与える問い合わせ 5〜12 回からなる列が 31 本．各呼び出しは 100 万衝突で打ち切り）では，ソルバーをそのまま使い回すと衝突は合計 1,080 万回で，10 万衝突を超える問い合わせを含む列が 14 本ありました．呼び出しのたびに活性度を戻すと合計 140 万回，そのような列は 2 本で，問い合わせごとに新しいソルバーを作った場合（140 万回，2 本）と同じ水準です．学習節を捨てる方法はかえって悪化しました（1,350 万回）．活性度に加えて保存した位相も戻す方法も悪化しました（200 万回）．新しいソルバーでも，このような問い合わせには裾の重さがあり，ごく一部は数十万回の衝突を要します．`solve_limited` で呼び出しに上限を設ければ，解き直す（例えば `reset_heuristic()` の後に）か，諦めることができます．

```rust
use oxisat::{Lit, SolveResult, Solver};

fn independent_queries(s: &mut Solver, queries: &[Lit]) -> Vec<SolveResult> {
    queries
        .iter()
        .map(|&q| {
            s.reset_heuristic(); // 新しいソルバーと同じに．ただし学習節は残す
            s.solve_with(&[q])
        })
        .collect()
}
```

`reset_heuristic()` は決定ヒューリスティックを新しいソルバーと同じ状態に戻します（`BranchHeuristic::reset`）．`Vsids` では活性度をすべて 0（`rnd_init_act` のときは新しいソルバーと同じ乱数の初期値）に，増分を 1 に戻し，ヒープを作り直します．`Vmtf` ではキューを変数を作った順に戻します．その前に乱数生成器を `random_seed` で初期化し直すので，乱数による初期の活性度とランダムな決定も新しいソルバーと同じになります．`reset_phases()` は保存した位相をすべて MiniSat の初期値（負）に戻します．どちらも学習節・節の活性度・統計には触れません．両方を呼び，学習節が無ければ，節が同じ状態にある限り，次の探索は新しいソルバーと同じ（決定と衝突が一致する）になります．ただし，それまでの伝播はたどった節のリテラルと監視の順序を入れ替えるので，含意を見つける順序が変わることがあります．どちらも探索と探索の間（決定レベル 0）で呼びます．外から呼ぶ限り常にそうなっています．

### 予算つきで解く

`solve_limited(&assumptions)` は，次の 3 つの制限のもとでの `solve_with` です．どれも既定では無効です．

| メソッド | 意味 | MiniSat |
|---|---|---|
| `set_conflict_budget(Option<u64>)` | `solve_limited` の 1 回の呼び出しで使ってよい衝突数．`None` は無制限 | `setConfBudget` |
| `set_propagation_budget(Option<u64>)` | 1 回の呼び出しで使ってよい伝播数（`Stats::propagations` の数え方） | `setPropBudget` |
| `budget_off()` | 両方の予算を `None` にする | `budgetOff` |
| `conflict_budget()`，`propagation_budget()` | 現在の予算 | |
| `interrupt_handle()` | `InterruptHandle`（`Clone + Send + Sync`）．その `interrupt()` で別のスレッドから探索を止める | `interrupt`（`asynch_interrupt`） |
| `clear_interrupt()`，`InterruptHandle::clear()` | フラグを下ろす | `clearInterrupt` |
| `solve_limited(&[Lit])` | `Some(Sat)`，`Some(Unsat)`，制限に達したら `None` | `solveLimited`（`l_Undef`） |

予算は **`solve_limited` の各呼び出しの開始時点から** 数えます．どの呼び出しも予算をまるごと使え，止まった探索はもう一度呼ぶだけで続けられます．MiniSat の `setConfBudget(x)` は呼ばれた時点の `conflicts + x` を記録するので，次に設定し直すまで，その後の呼び出しが予算を共有します．各呼び出しの直前に予算を設定する（ふつうの使い方）なら両者は一致します．制限は MiniSat と同じ箇所，つまり各決定の前と各リスタートの後で確かめるので，連続して起きた数回の衝突の分だけ，衝突数の予算を超えることがあります．

`None` が返った後，ソルバーは決定レベル 0 に戻っており，`okay()` のままです．`model()` と `conflict()` は空で，証明に空節は書きません．学習節・活性度・保存した位相は残り，`stats()` には止まるまでの仕事が含まれます．次の呼び出しはその状態から続けます．ただし，どの呼び出しとも同じく，予算・リスタートの列・学習節の上限は新しくなります．予算がなくフラグが下りていれば，`solve_limited` は `solve_with` とまったく同じに探索し，統計も一致します．

`solve()` と `solve_with()` は必ず答えを出します．予算もフラグも見ず，そのまま残します（MiniSat の `solve` は最初に `budgetOff()` を呼びます）．中断フラグは，MiniSat と同じく下ろすまで上がったままなので，その間 `solve_limited` はすぐに `None` を返します．ソルバーを複製すると，複製は自分専用のフラグを持ちます．

時間の上限は，フラグを上げるスレッドで作れます．

```rust
use std::time::Duration;
use oxisat::{SolveResult, Solver};

fn solve_with_timeout(s: &mut Solver, timeout: Duration) -> Option<SolveResult> {
    let handle = s.interrupt_handle();
    let (done_tx, done_rx) = std::sync::mpsc::channel::<()>();
    let timer = std::thread::spawn(move || {
        if done_rx.recv_timeout(timeout).is_err() {
            handle.interrupt(); // 時間切れ
        }
    });
    let result = s.solve_limited(&[]);
    let _ = done_tx.send(()); // まだ待っていればタイマーを止める
    timer.join().unwrap();
    s.clear_interrupt();
    result
}
```

重い問い合わせを，ヒューリスティックを戻して何度か解き直し，それでも駄目なら諦める例です．

```rust
use oxisat::{Lit, SolveResult, Solver};

fn query(s: &mut Solver, q: Lit) -> Option<SolveResult> {
    s.set_conflict_budget(Some(100_000));
    for _ in 0..3 {
        s.reset_heuristic();
        if let Some(r) = s.solve_limited(&[q]) {
            return Some(r);
        }
    }
    None
}
```

### インクリメンタルな API と MiniSat との対応

| oxisat | MiniSat 2.2 | |
|---|---|---|
| `solve()`，`solve_with(&a)` | `solve()`，`solve(assumps)` | 探索は同じ．oxisat は予算を消さない |
| `solve_limited(&a)` | `solveLimited(assumps)` | `l_Undef` は `None` |
| `set_conflict_budget(Some(x))` | `setConfBudget(x)` | oxisat は呼び出しごと，MiniSat は設定した時点から |
| `set_propagation_budget(Some(x))` | `setPropBudget(x)` | 同上 |
| `budget_off()` | `budgetOff()` | |
| `interrupt_handle().interrupt()`，`clear_interrupt()` | `interrupt()`，`clearInterrupt()` | |
| `conflict()` | `conflict` | |
| `reset_heuristic()` | — | 拡張 |
| `reset_phases()` | — | 拡張 |

### DIMACS ファイルから

```rust
use oxisat::{SolveResult, Solver, check_model, dimacs};

let cnf = dimacs::parse_str("p cnf 3 3\n1 2 0\n-1 3 0\n-3 0\n")?;
let mut s = Solver::new();
for _ in 0..cnf.num_vars {
    s.new_var();
}
for clause in &cnf.clauses {
    if !s.add_clause(clause) {
        break; // UNSAT already at level 0
    }
}
if s.solve() == SolveResult::Sat {
    let model: Vec<bool> = s.model().iter().map(|v| v.to_bool() == Some(true)).collect();
    assert!(check_model(&cnf, &model).is_ok());
}
```

`dimacs::parse_reader(reader)` と `dimacs::parse_str_with_warnings(text)` は，パーサの警告も返します．`check_model(&cnf, &model)` は，最初に偽になる節の番号を `Err(i)` で返します．`oxisat::reference::solve(&cnf)` は，テストの基準として残してある意図的に素朴な DPLL ソルバーです．

## オプション

`SolverOptions` が調整用のパラメータを持ちます．`SolverOptions::default()` は MiniSat 2.2 の値です．

```rust
use oxisat::{Solver, SolverOptions};

let opts = SolverOptions { ccmin_mode: 1, random_var_freq: 0.02, ..SolverOptions::default() };
let s = Solver::with_options(opts);
```

| フィールド | 既定値 | MiniSat のオプション |
|---|---|---|
| `var_decay` | 0.95 | `-var-decay` |
| `clause_decay` | 0.999 | `-cla-decay` |
| `random_var_freq` | 0.0 | `-rnd-freq` |
| `random_seed` | 91648253.0 | `-rnd-seed` |
| `ccmin_mode` | 2 | `-ccmin-mode` |
| `phase_saving` | 2 | `-phase-saving` |
| `rnd_pol` | false | （なし） |
| `rnd_init_act` | false | `-rnd-init` |
| `luby_restart` | true | `-luby` |
| `restart_first` | 100 | `-rfirst` |
| `restart_inc` | 2.0 | `-rinc` |
| `learntsize_factor` | 1/3 | （なし） |
| `learntsize_inc` | 1.1 | （なし） |
| `learntsize_adjust_start_confl` | 100 | （なし） |
| `learntsize_adjust_inc` | 1.5 | （なし） |
| `garbage_frac` | 0.20 | `-gc-frac` |
| `remove_satisfied` | true | （なし） |

既定以外のコンポーネントの定数（既定のコンポーネントは読みません）:

| フィールド | 既定値 | 使うもの |
|---|---|---|
| `glucose_k` | 0.8 | `Glucose` |
| `glucose_r` | 1.4 | `Glucose` |
| `glucose_lbd_queue` | 50 | `Glucose` |
| `glucose_trail_queue` | 5000 | `Glucose` |
| `glucose_blocking_min` | 10000 | `Glucose` |
| `reduce_first` | 2000 | `LbdReduction` |
| `reduce_inc` | 300 | `LbdReduction` |

## コンポーネントを選ぶ

`Solver` は 3 つの型パラメータを持ち，既定値は MiniSat のコンポーネントです．

```rust
pub struct Solver<B: BranchHeuristic = Vsids, R: RestartPolicy = Luby, D: ReductionPolicy = ActivityReduction> { .. }
```

`Solver::new()` と `Solver::with_options()` は既定の型にだけあります．任意の組み合わせは `with_components` で作ります．

```rust
use oxisat::{Glucose, LbdReduction, SolveResult, Solver, SolverOptions, Vmtf};

let opts = SolverOptions { glucose_k: 0.7, reduce_first: 4000, ..SolverOptions::default() };
let mut s = Solver::<Vmtf, Glucose, LbdReduction>::with_components(opts);
let x = s.new_var();
s.add_clause(&[x.neg_lit()]);
assert_eq!(s.solve(), SolveResult::Sat);
```

| 役割 | トレイト | 実装 |
|---|---|---|
| 決定ヒューリスティック | `BranchHeuristic` | `Vsids`（既定），`Vmtf` |
| リスタート方針 | `RestartPolicy` | `Luby`（既定．`luby_restart = false` で等比），`Glucose` |
| 学習節の削減 | `ReductionPolicy` | `ActivityReduction`（既定），`LbdReduction` |

コンポーネントは静的にディスパッチされます．トレイトの新しい実装も同じ方法で差し込めます．各メソッドがいつ呼ばれるかは [components.ja.md](components.ja.md) に，探索のどこに呼び出し点があるかは [architecture.ja.md](architecture.ja.md) に書いています．

## DRAT 証明

`Solver::set_proof` で設定した `ProofSink` は，すべての学習節，すべての節の削除，レベル 0 で短くなったすべての節，最後の空節を受け取ります．`DratWriter` はそれをテキストまたはバイナリの DRAT で書き出します．

```rust
use std::fs::File;
use oxisat::{DratFormat, DratWriter, SolveResult, Solver};

let mut s = Solver::new();
s.set_proof(Box::new(DratWriter::new(File::create("out.drat")?, DratFormat::Text)));
let a = s.new_var();
s.add_clause(&[a.pos_lit()]);
s.add_clause(&[a.neg_lit()]);
assert_eq!(s.solve(), SolveResult::Unsat);
s.flush_proof()?; // reports the first write error, if any
drop(s.take_proof()); // closes the file
```

シンクのメソッド（`add`，`delete`，`flush`）は探索中に失敗しません．ライタは最初の I/O エラーを保持して `flush` で返すので，I/O の問題で探索が変わることはありません．証明の有無にかかわらず，探索とその統計は同じです．`has_proof()` はシンクが設定されているかを返し，`take_proof()` はフラッシュせずにシンクを取り外します．証明をメモリに集めたいときは `ProofSink` を自分で実装します．
