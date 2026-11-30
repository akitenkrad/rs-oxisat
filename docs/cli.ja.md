[English](cli.md) | **日本語**

# コマンドライン

```text
oxisat [OPTIONS] [FILE]
```

`oxisat` は DIMACS CNF を `FILE` から（`FILE` を省くと標準入力から）読み，解いて，結果を SAT competition の形式で出力します．`cargo build --release` でビルドすると，バイナリは `target/release/oxisat` にできます．

## 使い方の表示

`oxisat -h`（または `--help`）は次を出力します．

```text
usage: oxisat [OPTIONS] [FILE]

Reads a DIMACS CNF from FILE, or stdin if absent.
Exit code: 10 = SATISFIABLE, 20 = UNSATISFIABLE, 0 = UNKNOWN (budget used up), 1 = error.

Proof output:
  --proof <path>, --proof=<path>  write a DRAT proof to <path>
  --proof-format text|binary      DRAT format (default: text)

Options (MiniSat 2.2 core syntax and defaults):
  -rnd-init, -no-rnd-init      randomise the initial activity (default: off)
  -luby, -no-luby              Luby restart sequence (default: on)
  -rnd-freq=<double> [0, 1]    random decision frequency (default: 0)
  -rnd-seed=<double> (0, inf)  random seed (default: 91648253)
  -var-decay=<double> (0, 1)   variable activity decay (default: 0.95)
  -cla-decay=<double> (0, 1)   clause activity decay (default: 0.999)
  -rinc=<double> (1, inf)      restart interval increase factor (default: 2)
  -gc-frac=<double> (0, inf)   wasted fraction that triggers GC (default: 0.2)
  -rfirst=<int32> [1, imax]    base restart interval (default: 100)
  -ccmin-mode=<int32> [0, 2]   conflict clause minimisation (default: 2)
  -phase-saving=<int32> [0, 2] phase saving level (default: 2)

Components (defaults are MiniSat 2.2's):
  -branch=vsids|vmtf           decision heuristic (default: vsids)
  -restart=luby|glucose        restart policy (default: luby)
  -reduce=activity|lbd         learnt-clause reduction (default: activity)
  -glucose-k=<double> (0, inf) glucose restart factor K (default: 0.8)
  -glucose-r=<double> (0, inf) glucose blocking factor R (default: 1.4)
  -reduce-first=<int32> [1, imax] lbd: conflicts before the first reduction (default: 2000)
  -reduce-inc=<int32> [0, imax]   lbd: interval growth in conflicts (default: 300)

Limits (not in MiniSat's main; prints s UNKNOWN when one is reached):
  -conf-budget=<int64> [0, imax] stop after about this many conflicts (default: none)
  -prop-budget=<int64> [0, imax] stop after about this many propagations (default: none)
```

## 入力

DIMACS CNF を受け付けます．`c` で始まるコメント行と空行はどこにあってもかまいません．`p cnf <vars> <clauses>` ヘッダは省略できます．節は `0` で終わり，1 つの節が複数行にまたがっても，1 行に複数の節が並んでもかまいません．`%` で始まる行で読み込みを止めるので，SATLIB のファイルはそのまま読めます．最後の `0` の欠落や，ヘッダと異なる節数・変数番号は `c warning:` 行で報告し，実行は続けます．空節があれば式は UNSAT です．

MiniSat の `core/Main.cc` と同じく，変数はそれまでに現れた最大の番号まで必要に応じて作られます．ヘッダで宣言されたのに一度も使われない変数は，モデルでは `false` として出力されます．

## MiniSat 形式のオプション

探索のオプションは MiniSat 2.2 の `core` の構文に従います．値は `-name=value`，真偽値は `-name` / `-no-name` で指定します．名前・既定値・範囲は MiniSat と同じです（`[` `]` は端を含み，`(` `)` は含みません）．範囲外の値，形式の誤った値，未知のオプションはエラー（終了コード 1）です．

| オプション | `SolverOptions` のフィールド | 意味 |
|---|---|---|
| `-var-decay` | `var_decay` | 変数の活性度の減衰率 |
| `-cla-decay` | `clause_decay` | 節の活性度の減衰率 |
| `-rnd-freq` | `random_var_freq` | ランダムな決定の頻度 |
| `-rnd-seed` | `random_seed` | MiniSat の擬似乱数生成器の種 |
| `-ccmin-mode` | `ccmin_mode` | 学習節の最小化: 0 なし，1 基本，2 深い |
| `-phase-saving` | `phase_saving` | 0 なし，1 限定，2 完全 |
| `-rnd-init` / `-no-rnd-init` | `rnd_init_act` | 活性度の初期値を小さな乱数にする |
| `-luby` / `-no-luby` | `luby_restart` | Luby 列でリスタートする（指定しなければ等比） |
| `-rfirst` | `restart_first` | リスタート間隔の基本値（衝突数） |
| `-rinc` | `restart_inc` | リスタート間隔の増加率 |
| `-gc-frac` | `garbage_frac` | ガベージコレクションを起こすアリーナの無駄の割合 |

## コンポーネントのオプション

同じ構文でコンポーネントを選びます（[components.ja.md](components.ja.md) を参照）．既定値は MiniSat 2.2 のもので，既定のままなら探索は C++ 版 MiniSat 2.2.0 とまったく同じです．

| オプション | 値 | 既定値 |
|---|---|---|
| `-branch` | `vsids`，`vmtf` | `vsids` |
| `-restart` | `luby`，`glucose` | `luby` |
| `-reduce` | `activity`，`lbd` | `activity` |

既定以外のコンポーネントの定数:

| オプション | 使うもの | 既定値 |
|---|---|---|
| `-glucose-k` | `-restart=glucose`: 直近の LBD の平均に K を掛けた値が全体の平均を超えたらリスタートする | 0.8 |
| `-glucose-r` | `-restart=glucose`: トレイルが直近の平均の R 倍より長ければリスタートを止める | 1.4 |
| `-reduce-first` | `-reduce=lbd`: 最初の削減までの衝突数 | 2000 |
| `-reduce-inc` | `-reduce=lbd`: 削減の間隔の増分（衝突数） | 300 |

既定のコンポーネントはこれらの定数を読みません．8 通りの組み合わせは，それぞれ別々にコンパイル（単相化）されたソルバーです．

## 制限

`-conf-budget=<n>` と `-prop-budget=<n>` は，およそ `n` 回の衝突，または `n` 回の伝播で探索を止めます（ライブラリの `solve_limited` と `set_conflict_budget`／`set_propagation_budget`．[library.ja.md](library.ja.md#予算つきで解く) を参照）．制限は各決定の前に確かめるので，衝突数の予算を数回分超えることがあります．制限に達したときは，いつもどおり統計を出力した後に `s UNKNOWN` を出力し，終了コードは 0 です．これは MiniSat の `main` が答えの定まらないときにすることと同じです．MiniSat の `main` にはこのオプションはありません（`-cpu-lim` と `-mem-lim` があります）．指定しなければ探索はこれまでどおりの `solve` です．

## 証明のオプション

`--proof <path>`（または `--proof=<path>`）は DRAT 証明を `<path>` に書き出します．形式は `--proof-format text|binary` で選びます（既定は `text`）．この 2 つは MiniSat の 1 文字ダッシュのオプションと衝突しないようにダッシュを 2 つ付けており，コマンドラインのどこに置いてもかまいません．`--proof` なしの `--proof-format` はエラーです．答えが SAT のときも証明は書き出され，閉じられます．証明を書いても探索とその統計は変わりません．証明は drat-trim で検査できます．

```bash
target/release/oxisat --proof out.drat file.cnf
drat-trim file.cnf out.drat
```

## 出力

統計を `c` 行で出力し，その後に答えを出力します．例:

```text
c variables:    3
c clauses:      3
c parse time:   0.000026 s
c components:   vsids luby activity
c solver vars:  3
c decisions:    1
c rnd decisions: 0
c propagations: 3
c conflicts:    0
c learnts:      0
c learnt lits:  0
c max lits:     0
c restarts:     0
c reduce dbs:   0
c removed lrnt: 0
c gcs:          1
c solve time:   0.000002 s
s SATISFIABLE
v -1 2 -3 0
```

| 行 | 意味 |
|---|---|
| `c warning:` | パーサの警告（あれば） |
| `c variables`，`c clauses` | 入力の変数の数と節の数 |
| `c components` | 選んだ分岐・リスタート・削減のコンポーネント |
| `c solver vars` | ソルバーが作った変数の数 |
| `c decisions`，`c rnd decisions` | 決定の回数と，そのうちランダムな決定の回数 |
| `c propagations`，`c conflicts` | MiniSat と同じ数え方の伝播と衝突の回数 |
| `c learnts`，`c learnt lits`，`c max lits` | 学習節とそのリテラル |
| `c restarts`，`c reduce dbs`，`c removed lrnt` | リスタート，データベース削減，削除した学習節の数 |
| `c gcs` | 節アリーナのガベージコレクションの回数 |
| `s SATISFIABLE` と `v ... 0` | モデル．1 行約 80 文字で，`0` で終わる |
| `s UNSATISFIABLE` | モデルが存在しない |
| `s UNKNOWN` | 先に制限（`-conf-budget`，`-prop-budget`）に達した |

モデルはすべて，出力する前に入力に対して検査されます．

## 終了コード

| コード | 意味 |
|---|---|
| 10 | SATISFIABLE |
| 20 | UNSATISFIABLE |
| 0 | UNKNOWN: 制限に達した |
| 1 | エラー: 不正なオプション，読めない・形式の誤った入力，証明の書き込みの失敗（答えの後に報告） |

`-h` / `--help` は 0 で終了します．

## トレース

環境変数 `OXISAT_TRACE=1` を設定すると，ソルバーはすべての決定・衝突・学習節を標準エラーに出力します．小さなインスタンスのデバッグ用です．
