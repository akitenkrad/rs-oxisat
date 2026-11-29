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
