[English](architecture.md) | **日本語**

# アーキテクチャ

oxisat は MiniSat 2.2 の `core/Solver.cc` の構成に関数単位で沿っています．探索を C++ 版ソルバーとインスタンスごとに比べられるようにするためです．Rust の所有権の規則のために形を変える必要がある箇所（借用や，節への参照の持ち方）では，データの配置は違いますが，処理の順序は保っています．

## モジュール

| モジュール | 内容 | MiniSat 2.2 で対応するもの |
|---|---|---|
| `types` | `Var`，`Lit`，`LBool` | `core/SolverTypes.h` |
| `dimacs` | DIMACS CNF のパーサ，`Cnf`，警告とエラー | `core/Dimacs.h` |
| `clause` | 節アリーナ `ClauseAllocator`，`CRef` | `core/SolverTypes.h` の `ClauseAllocator`，`mtl/Alloc.h` |
| `solver` | `Solver`，`SolverOptions`，`Stats`，`CoreResult`，`Models`．伝播，解析，探索，削減，単純化，ガベージコレクションと，その上に作った拡張（確定した値，選択変数，極小コア，モデルの列挙） | `core/Solver.h`，`core/Solver.cc` |
| `heap` | 活性度で順序づけた変数の二分ヒープ | `mtl/Heap.h` |
| `sort` | MiniSat 独自のソート（選択ソート，次いでクイックソート） | `mtl/Sort.h` |
| `branch` | `BranchHeuristic`，`Vsids`，`Vmtf` | `core/Solver.cc` の VSIDS の部分 |
| `restart` | `RestartPolicy`，`Luby`，`Glucose` | `Solver::solve_` のリスタートのループ |
| `reduction` | `ReductionPolicy`，`ActivityReduction`，`LbdReduction` | `reduceDB` と節の活性度 |
| `proof` | `ProofSink`，`DratWriter`，`DratFormat`．`LratSink`，`LratWriter`，`LratFormat`（ソルバー側の LRAT の処理は `solver/lrat.rs`） | （MiniSat の DRUP パッチ）．LRAT は MiniSat には無い |
| `progress` | `ProgressSink`，`ProgressTable`，`Progress` | `Solver::solve_`／`search` の `verbosity >= 1` の表 |
| `check` | `check_model` | |
| `reference` | テストの基準として残している素朴な DPLL | |
| `main.rs` | `oxisat` バイナリ | `core/Main.cc` |

`heap.rs` と `sort.rs` は MiniSat の `mtl` を 1 行ずつ移植しています．等しいキーの間の順序を C++ のコードと同じに決める必要があるからです．ヒープは同じ活性度の 2 つの変数のどちらを選ぶかを決め，ソートは `reduce_db` が学習節のどちらの半分を消すかを決めます．

## 節アリーナ

節はすべて 1 本の平坦な `Vec<u32>` のアリーナに置かれ，ヘッダ語のオフセットである `CRef` で参照されます．節ごとのメモリ確保も `Rc`/`RefCell` もありません．節はヘッダ語，リテラル，そして学習節ではさらに活性度を `f32` のビット列で持つ追加の 1 語からなります．LRAT 証明を書いている間は，各節の前に LRAT の節 ID を持つ 2 語が付きます．この 2 語はアリーナの語数の勘定に入れないので，ガベージコレクションは ID が無いときと同じ時点で起きます．

```text
 31                               6   5   4   3   2   1   0
+-----------------------------------+---+---+---+---+---+---+
|             size (26 bits)        | R | X | M | B | D | L |
+-----------------------------------+---+---+---+---+---+---+
```

- `L`: 学習節，`D`: 削除済み，`B`: LBD の語を持つ，`M`: 予約（MiniSat の `mark`），`X`: 追加の（活性度の）語を持つ，`R`: ガベージコレクションで移動済み（このとき最初のリテラルの語が移動先の `CRef` を持つ）．
- `size`: 最大 2^26 − 1 個のリテラル．

節を解放しても，その語を無駄として数えるだけです．無駄の割合が `garbage_frac` を超えると，ソルバーは生きている節をすべて新しいアリーナに写し，そこへの参照（監視，理由節，節のリスト）をすべて付け替えてから，2 つのアリーナを入れ替えます．MiniSat の `garbageCollect` / `relocAll` と同じです．

### LBD の格納

削減方針が LBD を格納する場合（`ReductionPolicy::STORES_LBD`．`LbdReduction` では true）は，学習節を確保するときに活性度の語の後ろにもう 1 語を足して LBD を持たせ，ヘッダのビット `B` を立てます．それ以外の節と，既定の組み合わせのすべての節は MiniSat の配置のままなので，既定のメモリ使用量は変わりません．LBD は，リスタート方針が必要とする場合（`RestartPolicy::NEEDS_LBD`）か削減方針が格納する場合に，衝突の解析の直後に計算します．どちらも関連定数なので，既定の組み合わせでは計算そのものがコンパイル時に消えます．

## 監視リテラルと伝播

単位伝播はブロッカー付きの 2 監視リテラルで行い，MiniSat 2.2 の `propagate` を移植したものです．節 `c` について，`Watcher { cref, blocker }` を `¬c[0]` と `¬c[1]` のリストに置きます．リテラル `p` が真になると，`propagate` は `p` のリストをたどります．ブロッカーが真ならその節を読まずに飛ばします．そうでなければ偽のリテラルを位置 1 に移し，`c[2..]` から偽でない新しい監視先を探します．見つからなければ，その節は単位節（`c[0]` をキューに入れる）か衝突です．バックトラックのときに監視リストには触れません．

節を取り除くときに監視リストは探しません．節に削除の印を付け，その 2 つのリストを汚れたものとして印を付けるだけです．汚れたリストは，毎回の `propagate` の始めとガベージコレクションの前に掃除します（MiniSat の `OccLists` の `smudge` と `cleanAll`）．

割り当て（`assigns`），各変数の決定レベルと理由節，レベルの境界を持つトレイルは，MiniSat と同じく，変数または位置で添字づけした素朴なベクタです．

## 探索とコンポーネントの呼び出し点

`solve` がリスタートのループを，`search` が CDCL のループを回します．伝播し，衝突したら解析し（第 1 UIP，続けて `ccmin_mode` に応じた最小化），バックジャンプし，学習節を格納してその主張リテラルをキューに入れます．衝突がなければ，リスタートの要否を確かめ，レベル 0 で単純化し，時期が来ていれば学習節のデータベースを削減し，決定を行います．

仮定があるとき（`solve_with`）は，決定レベル `i + 1` が仮定 `i` に対応します．決定ヒューリスティックに問い合わせる前に次の仮定を決定し（すでに真なら空の決定レベルを開き），偽の仮定に出会ったら `analyze_final` で探索を終えます．`analyze_final` は理由節をたどってトレイルを遡り，原因となった仮定を集めて `conflict` を作ります．仮定がなければこの処理は比較 1 回だけなので，既定の探索は変わりません．

`solve_limited` は同じループを資源の制限つきで回します（MiniSat の `withinBudget`）．リスタートの判定と並べて，また `search` がリスタートのために返った後にもう一度，衝突と伝播の回数をこの呼び出しの上限と比べ，中断フラグを読みます．どれかに達したら，探索は答えを出さずにレベル 0 で返ります．`solve` と `solve_with` は，この判定を含まないようにコンパイルしたループの写し（const ジェネリクスの引数）を使うので，既定の探索は回数の上でもコードの上でも変わりません．

3 つのコンポーネントのトレイトは，このループの決まった箇所で呼ばれます．

| トレイト | 呼び出し元 |
|---|---|
| `BranchHeuristic` | `new_var`（変数を作ったとき），`analyze`（出会った変数ごとの活性度の加算），`search`（各衝突の後），`cancel_until`（割り当てを外す変数ごと），`pick_branch_lit`（次の決定），`simplify`（レベル 0 の単純化の後の作り直し），`reset_heuristic`（新しいソルバーの状態に戻す） |
| `RestartPolicy` | `solve`（`solve` の始め，各 `search` の前，リスタートの後），`search`（各衝突と，衝突のない伝播の後のリスタートの判定） |
| `ReductionPolicy` | `solve`（始め），`search`（学習節の格納ごと，各衝突，各決定の前の削減の判定），`analyze`（学習節が解析に関わったとき），`reduce_db`（順序づけと削除） |

`propagate` はどのコンポーネントも呼びません．トレイル，レベル，理由節，アリーナと監視，衝突の解析と最小化，保存した極性，`decision` フラグ，MiniSat の乱数生成器，`simplify`，ガベージコレクション，証明はソルバー自身が持ちます．方針が節を消すことはなく，どの節を消すかを `reduce_db` に伝えるだけです．呼び出しは型パラメータ `Solver<B, R, D>` を通じて静的にディスパッチされるので，既定の組み合わせはトレイトのないソルバーと同じコードにコンパイルされます．メソッドごとの詳しい表は [components.ja.md](components.ja.md) にあります．

## 証明の出力

ソルバーは `ProofSink` がある場合，次をそこへ報告します．最小化した後のすべての学習節（単位節を含む），`reduce_db` または `simplify` が消したすべての節，`add_clause` でレベル 0 の割り当てによって短くなった問題節（短くなった節を加え，次に元の節を消す），そして節集合が UNSAT と分かった時点での空節です．シンクは観察するだけで，探索がシンクを読むことはありません．

## unsafe コード

ソルバーの `unsafe` なアクセスは，すべて `propagate` とその補助関数にあり，最も重いループで境界検査を省くためのものです．それぞれに不変条件を述べた `// SAFETY:` コメントと，同じ条件の `debug_assert!` があり，デバッグビルドのテストがその条件を検査します．

| 箇所 | 不変条件 |
|---|---|
| `ClauseAllocator::lits_mut_unchecked`（`clause.rs`）．調べる節ごとに 1 回 | `CRef` は掃除済みのリストの監視から来るので，アリーナの生きている節を指す．削除済みの節の監視は `propagate` の始めのリストの掃除で落とされ，ガベージコレクションは残すすべての監視を付け替える |
| `put_watcher` と `ws.get_unchecked(i)`（`solver.rs`）．監視リストのループの読み出しと書き込みの位置 | ループの間ずっと `j <= i < ws.len()` が成り立つ |
| `var_value`（`solver.rs`）．リテラルの変数の値 | 節や監視の中のリテラルはどれも作成済みの変数を持つ（`add_clause` がそれを assert し，学習節はトレイルのリテラルからなる）ので，その添字は `assigns` の範囲内にある |

このほか，`ClauseAllocator::lits` / `lits_mut` はアリーナの `u32` の語を `Lit` として見ています．これは `Lit` が `u32` の上の `#[repr(transparent)]` であることに依っています．unsafe なアクセスの効果の計測は [benchmarks.ja.md](benchmarks.ja.md) にあります．
