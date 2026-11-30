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
Exit code: 10 = SATISFIABLE, 20 = UNSATISFIABLE, 0 = UNKNOWN (a limit was reached), 1 = error.

Proof output:
  --proof <path>, --proof=<path>  write a DRAT proof to <path>
  --proof-format text|binary      DRAT format (default: text)
  --lrat <path>, --lrat=<path>    write an LRAT proof to <path> (not with --proof)
  --lrat-format text|binary       LRAT format (default: text)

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

Preprocessing (MiniSat 2.2 simp; off by default here, on by default in MiniSat simp):
  -pre, -no-pre                variable elimination before the search (default: off)
  -elim, -no-elim              perform variable elimination (default: on)
  -asymm, -no-asymm            shrink clauses by asymmetric branching (default: off)
  -rcheck, -no-rcheck          check if a clause is already implied (default: off)
  -grow=<int32>                allow elimination to grow the clause count by this (default: 0)
  -cl-lim=<int32> [-1, imax]   no resolvent longer than this; -1 = no limit (default: 20)
  -sub-lim=<int32> [-1, imax]  no subsumption against longer clauses; -1 = no limit (default: 1000)
  -simp-gc-frac=<double> (0, inf) wasted fraction that triggers GC while preprocessing (default: 0.5)

Limits (not in MiniSat's main; prints s UNKNOWN when one is reached):
  -conf-budget=<int64> [0, imax] stop after about this many conflicts (default: none)
  -prop-budget=<int64> [0, imax] stop after about this many propagations (default: none)
  -time-limit=<double> (0, inf)  stop after this many seconds, wall clock (default: none)

Output:
  -verb=<int32> [0, 2]         0 = answer only, 1 = statistics, 2 = progress table (default: 1)
  -stats-json=<path>           write the answer and the statistics as JSON to <path>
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

`-conf-budget=<n>` と `-prop-budget=<n>` は，およそ `n` 回の衝突，または `n` 回の伝播で探索を止めます（ライブラリの `solve_limited` と `set_conflict_budget`／`set_propagation_budget`．[library.ja.md](library.ja.md#予算つきで解く) を参照）．`-time-limit=<seconds>` は，プログラムの開始からその時間（**壁時計**の時間．読み込みと節の追加を含む）が経った時点で探索を止めます（ライブラリの `set_time_budget` に残り時間を渡します）．制限は各決定の前と各リスタートの後に確かめるので，衝突数の予算を数回分，時間の上限をその間隔の分だけ超えることがあります．制限に達したときは，いつもどおり統計を出力した後に `s UNKNOWN` を出力し，終了コードは 0 です．これは MiniSat の `main` が答えの定まらないときにすることと同じです．これらを指定しなければ探索はこれまでどおりの `solve` です．

MiniSat の `main` には衝突数や伝播数の予算はありません．あるのは `-cpu-lim=<seconds>` と `-mem-lim` で，`-cpu-lim` は `setrlimit` でプロセスの **CPU 時間** を制限し，制限のシグナルが届くと `INDETERMINATE` を出力します．`-time-limit` は代わりに壁時計の時間（`std::time::Instant`）を測るので，プロセスが CPU を待っている時間も数えます．メモリの制限はありません．

## 前処理

`-pre` は変数消去，すなわち MiniSat 2.2 の `simp` の前処理を有効にします（ライブラリの `enable_preprocessing`．[library.ja.md](library.ja.md#前処理変数消去) を参照）．節を読み込んだ後に，MiniSat の `simp/Main.cc` と同じく `eliminate(true)` を 1 回実行し，それで節集合が充足不能と分かればその場で UNSAT を報告します．そうでなければ通常どおり探索します．オプションは MiniSat の `simp` のバイナリのもので，名前・既定値・範囲も同じです．

| オプション | `SimpOptions` のフィールド | 意味 | 既定値 |
|---|---|---|---|
| `-pre` / `-no-pre` | （`enable_preprocessing`） | 前処理をするかどうか | **off** |
| `-elim` / `-no-elim` | `use_elim` | 変数消去 | on |
| `-asymm` / `-no-asymm` | `use_asymm` | 非対称分岐で節を短くする | off |
| `-rcheck` / `-no-rcheck` | `use_rcheck` | 単位伝播で導かれると分かった節を加えない | off |
| `-grow=<int32>` | `grow` | 1 回の消去で節の数がこれだけ増えるのを許す | 0 |
| `-cl-lim=<int32> [-1, imax]` | `clause_lim` | これより長い融合節を作らない（-1 は無制限） | 20 |
| `-sub-lim=<int32> [-1, imax]` | `subsumption_lim` | これより長い節に対しては包摂を調べない（-1 は無制限） | 1000 |
| `-simp-gc-frac=<double> (0, inf)` | `simp_garbage_frac` | 前処理中にガベージコレクションを起こす無駄なアリーナの割合 | 0.5 |

**既定値は MiniSat の `simp` のバイナリと違います**．MiniSat の `simp` は `-no-pre` を付けない限り前処理をしますが，oxisat の既定は `-no-pre` です．既定の出力と探索を MiniSat の `core` のバイナリと同じに保ち，`scripts/compare-minisat.sh` がそれと比べ続けられるようにするためです．`-pre` を付けたときの探索は，既定値の MiniSat の `simp` のバイナリと同じです．確認した SATLIB のセットでは，答え，衝突・決定・伝播の回数，消去した変数の数が一致します（[verification.ja.md](verification.ja.md#scriptscompare-minisat-simpsh-minisat-simp-との一致) を参照）．MiniSat の `-dimacs=<file>`（単純化した CNF を書き出して終わる）は実装していません．制限（`-conf-budget`，`-prop-budget`，`-time-limit`）は探索にかかり，前処理にはかかりません．

`-pre` を付け，`-verb=1` 以上のときは，`c parse time` の後に 2 行，`c gcs` の後に 1 行が加わります．

```text
c |  Eliminated clauses:           0.01 Mb
c simp time:    0.000412 s
...
c elim vars:    37
```

`c |  Eliminated clauses` は MiniSat の行で，モデルの拡張のために取っておく節の大きさです．変数を 1 つでも消去したときだけ出力します．`c simp time` は前処理の時間，`c elim vars` は消去した変数の数です（MiniSat の `eliminated_vars`．MiniSat の `simp` のバイナリは出力しません）．`-pre` を付けなければ，これらの行はどれも出力しません．`-pre` と同時に証明（`--proof`）を書くと，証明には前処理の融合節と削除も含まれ，drat-trim で検証できます．

## 出力の詳しさ

`-verb=<n>` は出力の量を決めます．MiniSat の `-verb`（`0=silent, 1=some, 2=more`，範囲 [0, 2]）にあたります．

| `-verb` | 出力 |
|---|---|
| `0` | 答え（`s` 行と `v` 行）とパーサの警告だけ |
| `1`（既定） | 統計を `c` 行で出力してから答え．以下に書く出力で，これまでの版から変わらない |
| `2` | `1` に加えて，解いている間に MiniSat の進捗表を出す |

`-verb=2` では，表は `c parse time` の後，`c components` の前に出ます．各行は MiniSat の行の前に `c ` を付けたもので，出力は SAT competition の形式のままです．MiniSat の `printf` と同じく標準出力に，探索の進みに合わせて 1 行ずつ書きます．探索の開始時に見出しを，衝突 100，250，475，812，…回の後（MiniSat の学習節の上限が増えるたび）に 1 行を，探索の終わりに区切り線を出します．

```text
c ============================[ Search Statistics ]==============================
c | Conflicts |          ORIGINAL         |          LEARNT          | Progress |
c |           |    Vars  Clauses Literals |    Limit  Clauses Lit/Cl |          |
c ===============================================================================
c |       100 |     250     1065     3195 |      390      100     13 |  0.002 % |
c |       250 |     250     1065     3195 |      429      250     13 |  0.002 % |
c ...
c ===============================================================================
```

既定のコンポーネントでは，各行は C++ の MiniSat 2.2.0 が `-verb=1` で出す行と 1 文字違わず同じです（列の意味は [library.ja.md](library.ja.md#進捗表示) を参照）．`-reduce=lbd` では学習節の上限が無いので，`Limit` の列は `-` になります．

MiniSat は既定の verbosity 1 で表を出しますが，oxisat の既定の出力に表はありませんでした．MiniSat の言葉で言えば，既定の出力（`-verb=1`）は MiniSat の verbosity 1 のうち表を除いた統計の部分（探索前の問題の規模と読み込み時間，探索後のカウンタ）にあたり，`-verb=0` は MiniSat の verbosity 0（答えだけ）にあたります．既定の出力を変えないために，表はレベル 2 に移しました．MiniSat 自身のレベル 2 は，コアのソルバーの出力に何も足しません．

## 統計の JSON

`-stats-json=<path>` は，`-verb` によらず，答えと実行の統計を 1 つの JSON オブジェクト（と改行）として `<path>` に書きます．

```json
{"result":"UNSATISFIABLE","exit_code":20,"variables":42,"clauses":133,"solver_vars":42,
 "components":"vsids luby activity","conf_budget":null,"prop_budget":null,"time_limit":null,
 "parse_time":0.000123,"solve_time":0.002772,
 "stats":{"decisions":2357,"rnd_decisions":0,"propagations":26558,"conflicts":1898,
          "learnts":1897,"learnt_literals":21178,"max_literals":23950,"tot_literals":21178,
          "restarts":12,"reduce_dbs":47,"removed_learnts":1838,"gcs":48}}
```

鳩の巣原理 PHP(7, 6) での例です（ここでは折り返しています．ファイルでは 1 行です）．

| メンバー | 意味 |
|---|---|
| `result` | `SATISFIABLE`，`UNSATISFIABLE`，`UNKNOWN` のいずれか |
| `exit_code` | 10，20，0 のいずれか |
| `variables`，`clauses` | 入力の変数の数（ヘッダ）と節の数 |
| `solver_vars` | ソルバーが作った変数の数 |
| `components` | `c components` 行と同じ |
| `conf_budget`，`prop_budget`，`time_limit` | 指定した制限．無ければ `null` |
| `parse_time`，`solve_time` | 秒 |
| `stats` | ライブラリの `Stats` の全フィールド．名前はフィールド名と同じ（`Stats::to_json`） |
| `simp_time`，`simp` | `-pre` のときだけ．前処理の時間（秒）と，ライブラリの `SimpStats` の全フィールド（`SimpStats::to_json`） |

ファイルは答えを出力した後に書きます．書けなかったときはその時点で報告し，終了コードは 1 です．

## 証明のオプション

`--proof <path>`（または `--proof=<path>`）は DRAT 証明を `<path>` に書き出します．形式は `--proof-format text|binary` で選びます（既定は `text`）．この 2 つは MiniSat の 1 文字ダッシュのオプションと衝突しないようにダッシュを 2 つ付けており，コマンドラインのどこに置いてもかまいません．`--proof` なしの `--proof-format` はエラーです．答えが SAT のときも証明は書き出され，閉じられます．証明を書いても探索とその統計は変わりません．証明は drat-trim で検査できます．

```bash
target/release/oxisat --proof out.drat file.cnf
drat-trim file.cnf out.drat
```

`--lrat <path>`（または `--lrat=<path>`）は代わりに LRAT 証明を書き出します．形式は `--lrat-format text|binary` で選びます（既定は `text`）．中身は [library.ja.md](library.ja.md#lrat-証明) を参照してください．入力節にはファイル内の順に 1，2，… と ID を振り（ソルバーが恒真や充足済みとして捨てる節も数えます），導いた節にはファイルの節の数より後の ID を振るので，証明はファイルそのものに対して検査できます．`--lrat` なしの `--lrat-format` はエラーで，`--lrat` と `--proof` を同時に指定するのもエラーです（終了コード 1．1 回の実行で書く証明は 1 つです）．DRAT と同じく，答えが SAT のときも証明は書き出され，探索とその統計は変わらず，`-pre` とも併用できます．テキスト形式は drat-trim のリポジトリにある `lrat-check` で検査できます．

```bash
target/release/oxisat --lrat out.lrat file.cnf
lrat-check file.cnf out.lrat    # prints "c VERIFIED"
```

`lrat-check` はテキスト形式しか読まないので，バイナリの証明は先にテキストに戻します（`scripts/check-lrat.sh` はそうしています）．なお，`lrat-check` は «ヒントが衝突に至らずに終わる空節» を受け付けてしまいます（[verification.ja.md](verification.ja.md#scriptscheck-lratsh-lrat-証明) を参照）．

## 出力

統計を `c` 行で出力し，その後に答えを出力します（既定の `-verb=1` のとき）．例:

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
| `c \|  Eliminated clauses`，`c simp time`，`c elim vars` | `-pre` のときだけ．[前処理](#前処理) を参照 |
| `s SATISFIABLE` と `v ... 0` | モデル．1 行約 80 文字で，`0` で終わる |
| `s UNSATISFIABLE` | モデルが存在しない |
| `s UNKNOWN` | 先に制限（`-conf-budget`，`-prop-budget`，`-time-limit`）に達した |

モデルはすべて，出力する前に入力に対して検査されます．

## 終了コード

| コード | 意味 |
|---|---|
| 10 | SATISFIABLE |
| 20 | UNSATISFIABLE |
| 0 | UNKNOWN: 制限に達した |
| 1 | エラー: 不正なオプション（`--proof` と `--lrat` の併用を含む），読めない・形式の誤った入力，証明または JSON ファイルの書き込みの失敗（答えの後に報告） |

`-h` / `--help` は 0 で終了します．

## トレース

環境変数 `OXISAT_TRACE=1` を設定すると，ソルバーはすべての決定・衝突・学習節を標準エラーに出力します．小さなインスタンスのデバッグ用です．
