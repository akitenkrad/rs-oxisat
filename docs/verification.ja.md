[English](verification.md) | **日本語**

# 検証

oxisat は互いに独立した 3 つの方法で検査しています．Rust のテスト（答え，モデル，学習節，証明を組み込みの基準と照らし合わせる），C++ 版 MiniSat 2.2.0 のコアソルバーとのインスタンスごとの比較（探索の統計が一致しなければならない），drat-trim による DRAT 証明の検査です．前処理（`-pre`）も同じやり方で C++ 版 MiniSat 2.2.0 の `simp` のソルバーと比べています．

まとめると，**既定の探索は MiniSat の core のソルバーと一致し，`-pre` を付けた探索は MiniSat の `simp` のソルバーと一致します．消去した変数の復活は MiniSat に無い拡張です**（MiniSat に比べる相手が無いので，基準 DPLL と前処理なしの oxisat に照らして検査しています）．

## テスト

```bash
cargo test                                   # unit, edge-case, CLI, differential, learning, stress, DRAT
cargo test --release -- --include-ignored    # also the slow SATLIB proof tests
cargo clippy --all-targets -- -D warnings
```

| ファイル | 検査する内容 |
|---|---|
| `tests/differential.rs` | ランダム 3-SAT 1,000 問（変数 20–50，節数 = round(4.26 × 変数の数)，種は固定）を oxisat，組み込みの基準 DPLL（`oxisat::reference`），[splr](https://crates.io/crates/splr) で解き，3 つの答えが一致することと，すべてのモデルが全節を満たすことを確かめる．さらに変数 60–100 の 300 問を splr とだけ比べる |
| `tests/learning.rs` | 学習節 `C` はどれも入力から導かれる（基準 DPLL で `CNF ∧ ¬C` が UNSAT になる）ことを，変数 20–40 の 300 問で，最小化の各モードについても確かめる |
| `tests/stress.rs` | リスタート，削減，単純化，ガベージコレクションが絶えず起きるオプションで解き，答えを基準 DPLL と splr に照らす．これらの処理が実際に走ったことも assert する．デバッグビルドでは，ガベージコレクションのたびに節データベースの不変条件も検査する |
| `tests/drat.rs` | UNSAT の証明はすべて，テキストとバイナリの両方で，`tests/common` の小さな前向き RUP 検査器で検査する．証明の有無で答えと統計が同じであることを確かめる．drat-trim があれば，一部の証明（と CLI の証明）を drat-trim でも検査する |
| `tests/components.rs` | 既定以外の 7 つのコンポーネントの組み合わせに，差分・学習節の健全性・ストレス・DRAT の検査を同じように行う |
| `tests/budget.rs` | `solve_limited`: 衝突数の予算・伝播数の予算・時間の予算・別スレッドからの中断で止まった後も，ソルバーは `okay` のままで，モデルと `conflict` は空，続けて呼べば正しい答えに達する（仮定つきでも）．止まったときに空節は書かれず，後の呼び出しで完了した反駁は RUP 検査器と drat-trim（`DRAT_TRIM`，または `bench/` の下のもの）を通る．制限が無ければ答えと統計が `solve_with` と一致する |
| `tests/reset.rs` | 何も学習しなかった問い合わせの後に `reset_heuristic` と `reset_phases` を呼ぶと，次の探索は答え・決定・衝突・伝播の回数まで新しいソルバーと一致する．`Vsids` と `Vmtf`，`rnd_init_act` とランダムな決定の有無のそれぞれで確かめ，戻さなければいずれかの場合で食い違うことも確かめる．学習節は残り，`BranchHeuristic::reset` を上書きしないヒューリスティックは状態を保つ |
| `tests/fixed.rs` | `fixed_value`／`fixed_literals`: `add_clause` のたびに，確定したリテラルがそれまでの節の単位伝播の閉包（素朴な伝播器で計算）とちょうど一致し，その伝播が矛盾するときに限りソルバーが UNSAT になる．解いても確定したリテラルは増えるだけで，どれも節集合から導かれる（基準 DPLL）．仮定は確定しない |
| `tests/core.rs` | `minimize_core`: コアは仮定の部分集合で，UNSAT で，極小である（どのリテラルを外しても残りが SAT になることを基準 DPLL で確かめる）ことを，ランダムな 300 問で確かめる．SAT のときに限り `None`，節集合が UNSAT なら空のコア．予算のもとでは，確認が止まったリテラルを残して `minimal: false` を返す |
| `tests/enumerate.rs` | `enumerate_models`／`models`: 射影の有無・仮定の有無のそれぞれで，見つかるモデルが総当たりの列挙と一致し，どれも 1 度だけ見つかる．列挙の後（止めた列挙の後も）解は元に戻る．証明を出力していても，列挙の後に見つけた UNSAT の答えの証明が drat-trim の後ろ向きモードと前向きモード（`-f`．すべての補題を検査）で VERIFIED になる．選択変数で節を有効・無効にできる |
| `tests/progress.rs` | `set_progress`: 3 つのコンポーネントの組み合わせで，答えと統計がシンクの無いときと一致する．各呼び出しの衝突 100，250，475，…回目の後に行が出て，`solve_start` と `solve_end` の間に収まる（止まった呼び出しでも） |
| `tests/simp.rs` | 前処理: オプションの組（既定，`eliminate(true)`，`asymm`，`rcheck`，制限なしの `grow`，消去なし，ガベージコレクションを毎回起こすもの）ごとにランダムな小さい CNF 400 問を解き，答えが基準 DPLL と一致し，すべてのモデルが（消去した変数も含めて）元の節を満たす．`solve` が自分で消去するとき．凍結した変数を仮定にして何度も解くと，前処理なしのソルバーと答えが一致し，復活は起きない．消去した変数を仮定や新しい節に使うと復活し（手で作った鎖の例で再帰的な復活も確かめる），答えは前処理なしと一致する．証明のシンクがあるときの復活は panic する．`models` と `minimize_core` はモデルの集合（総当たりとも一致）と極小コアが前処理なしと同じで，凍結の状態を元に戻す．予算と中断フラグで止まり，続けられる．UNSAT の証明はすべて RUP 検査器を通り，ライブラリの証明 40 個（後ろ向きと `-f`）と `oxisat -pre --proof` の証明を drat-trim が検証する．`-pre` の出力行，JSON のメンバー，オプションの範囲 |
| `tests/edge_cases.rs`，`tests/cli.rs` | ソルバーとパーサの境界的な場合，バイナリの出力形式と終了コード，`-time-limit`，`-verb` の各段（レベル 1 が既定の出力），`-stats-json` のファイル（パースして `c` 行と比べる） |

splr は開発時の依存（dev-dependency）にすぎません．SATLIB のファイルや drat-trim を使うテストは `bench/` の下を探し，なければメッセージを出して飛ばします．

## `bench/` に置く外部ツール

スクリプトは `bench/` の下に次のものがあることを前提にします（`bench/` は gitignore されているので，ここに置いたものはコミットされません）．

| パス | 中身 | 入手方法 |
|---|---|---|
| `bench/satlib/<set>/` | SATLIB のベンチマーク問題 | `scripts/fetch-satlib.sh`（後述） |
| `bench/minisat-2.2.0/core/minisat_release` | C++ 版 MiniSat 2.2.0 のコアソルバー | MiniSat 2.2.0 のソースのリリースを `bench/minisat-2.2.0` に展開し，`MROOT` にそのディレクトリを設定して `core/` で `make r` を実行し，リリース版のバイナリを作る．最近のコンパイラでは 2.2.0 のソースに移植性のための小さな修正が 2 つ要ることがある（`core/SolverTypes.h` の `mkLit` の `friend` 宣言に付いた既定引数と，macOS の `utils/System.cc` に欠けている `memUsedPeak`）．どちらも探索には影響しない．別の場所のバイナリを使うときは `MINISAT_CPP=<path>` で `compare-minisat.sh` に指定する |
| `bench/minisat-2.2.0/simp/minisat_release` | C++ 版 MiniSat 2.2.0 の `simp` のソルバー（変数消去） | 同じソースツリーで，`MROOT` を設定して `simp/` で `make r` を実行する．別の場所のバイナリを使うときは `MINISAT_SIMP_CPP=<path>` で `compare-minisat-simp.sh` に指定する |
| `bench/minisat-simp-stats/minisat_simp_stats` | 同じ `simp` のソルバーで，消去した変数の数を出力するもの | `simp/Main.cc` の写しの，各 `printStats(S);` の後に `printf("eliminated vars       : %d\n", S.eliminated_vars);` を足し，`simp` のビルドのオブジェクトと一緒にコンパイル・リンクする（`g++ -O3 -D NDEBUG -D __STDC_LIMIT_MACROS -D __STDC_FORMAT_MACROS -I<minisat> -c Main.cc` の後，`simp/SimpSolver.or`，`core/Solver.or`，`utils/Options.or`，`utils/System.or` と `-lz` でリンクする）．探索には手を入れず，行を足すだけ．`compare-minisat-simp.sh` はこれがあればこちらを使う |
| `bench/drat-trim/drat-trim` | 証明検査器 drat-trim | drat-trim を `bench/drat-trim` に clone し，`make` でビルドする |

### SATLIB

```text
# usage: scripts/fetch-satlib.sh <set> [<set> ...]
#   e.g. scripts/fetch-satlib.sh uf20-91 uuf50-218
#        scripts/fetch-satlib.sh uf50-218 uuf50-218 uf100-430 uuf100-430 uf250-1065 uuf250-1065
#        scripts/fetch-satlib.sh GCP/flat200-479 PLANNING/Logistics/logistics DIMACS/AIM/aim
```

`/` を含まない名前は，[SATLIB の RND3SAT のページ](https://www.cs.ubc.ca/~hoos/SATLIB/benchm.html) にある一様ランダム 3-SAT のセットです．`/` を含む名前は SATLIB の `Benchmarks/SAT` ディレクトリの下のパスで，最後の要素の名前で保存されます（例: `bench/satlib/flat200-479/`）．アーカイブ内の `*.cnf` は，すべて `bench/satlib/<name>/` に平らに置かれます．`.cnf` がすでにあるセットは飛ばし，`FORCE=1` で取り直します．SATLIB に `uuf20-91` はなく，充足不能なランダムセットで最も小さいのは `uuf50-218` です．

## スクリプト

スクリプトはどれも `target/release/oxisat` をビルドするか使います（先に `cargo build --release` を実行してください）．追加の MiniSat 形式のソルバーオプションはそのまま渡されます．

### `scripts/check-satlib.sh`: 答えの検査

```bash
scripts/check-satlib.sh bench/satlib/uf20-91 sat
scripts/check-satlib.sh bench/satlib/uuf50-218 unsat
scripts/check-satlib.sh bench/satlib/uf20-91 sat -restart=glucose -reduce=lbd
```

ディレクトリ内のすべての `.cnf` でバイナリを実行し，終了コード 10（`sat`）または 20（`unsat`）を期待します．モデルはバイナリ自身が検査します．成功と失敗の数，合計と問題ごとの最大の実時間を出力します．

### `scripts/compare-minisat.sh`: C++ 版 MiniSat との一致

```bash
scripts/compare-minisat.sh bench/satlib/uuf50-218
scripts/compare-minisat.sh bench/satlib/uf50-218 -rnd-freq=0.05 -ccmin-mode=1
```

2 つのソルバーを，各問題の同じ写し（C++ のパーサが受け付けないので SATLIB の `%` の後書きを除いたもの）の上で，同じオプションで走らせます．それぞれの答え，決定，衝突，伝播の回数と実時間を `bench/compare/<set>.tsv` に記録します．要約は答えの不一致の数（0 でなければならない）と，衝突・決定・伝播の回数が 3 つとも一致した問題の数を報告します．既定のオプションでは，すべての問題で 3 つとも一致する（"all three"）のが期待される結果です．例:

```text
uf50-218: 1000 instances (1000 SAT by C++)
  answer disagreements: 0, solver failures: 0
  identical conflicts: 1000/1000, identical decisions: 1000/1000, identical propagations: 1000/1000, all three: 1000/1000
```

`TIMEOUT=<seconds>` を設定すると，それより長くかかる実行を止めます（失敗として数えます）．比較したセットと結果の全体は [benchmarks.ja.md](benchmarks.ja.md) にあります．

### `scripts/compare-minisat-simp.sh`: MiniSat simp との一致

```bash
scripts/compare-minisat-simp.sh bench/satlib/uuf50-218
scripts/compare-minisat-simp.sh bench/satlib/flat200-479 -asymm
```

`compare-minisat.sh` と同じですが，相手は C++ 版の `simp` のソルバーで，oxisat のオプションには `-pre` を足します（MiniSat の `simp` は既定で前処理をするため）．C++ 版のバイナリが消去した変数の数を出力すれば（上の表を参照），それも比べます．結果は `bench/compare/simp_<set>.tsv` に書かれます．

MiniSat simp の既定のオプションで，[benchmarks.ja.md](benchmarks.ja.md) の SATLIB の 12 セット（5,387 問）を比べると，すべての問題で答えが同じで，衝突・決定・伝播の回数と消去した変数の数が一致します．

| セット | 問題数 | 一致（衝突・決定・伝播・消去） | 衝突の合計（両者） |
|---|---|---|---|
| uf20-91 | 1000 | 1000 | 4,882 |
| uf50-218 | 1000 | 1000 | 28,183 |
| uuf50-218 | 1000 | 1000 | 61,974 |
| uf100-430 | 1000 | 1000 | 215,895 |
| uuf100-430 | 1000 | 1000 | 475,463 |
| uf250-1065 | 100 | 100 | 13,615,242 |
| uuf250-1065 | 100 | 100 | 44,612,234 |
| flat200-479 | 100 | 100 | 51,975 |
| aim | 72 | 72 | 804 |
| ais | 4 | 4 | 128 |
| blocksworld | 7 | 7 | 898 |
| logistics | 4 | 4 | 554 |

既定以外の前処理のオプションは，uf50-218，uuf50-218，flat200-479，aim，ais，blocksworld，logistics（各 2,187 問）で比べました．`-asymm`，`-rcheck`，`-no-elim`，`-grow=2 -cl-lim=-1`，`-sub-lim=5 -simp-gc-frac=0.01` のどれでも，すべての問題で一致します．core のソルバーとの既定の比較（`compare-minisat.sh`，`-pre` なし）は前処理を入れても変わらず，5,387 問すべてで 3 つの回数が一致します．

`-pre` での証明: `scripts/check-drat.sh <set> -j 8 -pre` で，uuf50-218 の 1000/1000，uuf100-430 の 1000/1000，aim の UNSAT 24/24 が drat-trim で `s VERIFIED` になり，証明の有無で回数は同じです．

### `scripts/check-drat.sh`: DRAT 証明

```bash
scripts/check-drat.sh bench/satlib/uuf50-218 -j 8
scripts/check-drat.sh bench/satlib/uuf100-430 --binary
```

各問題について，証明なしで解き，`--proof` を付けてもう一度解き，答えと衝突・決定・伝播の回数が等しいことを求め，UNSAT なら drat-trim が `s VERIFIED` を出力することを求めます．結果は `bench/drat/<set>.tsv` に書かれ，要約は VERIFIED の数，証明の有無それぞれの求解時間，drat-trim の時間，証明の大きさを報告します．`-j N` で N 問を並列に走らせます．

### `scripts/compare-components.sh`: ほかのコンポーネントの組み合わせ

```bash
scripts/compare-components.sh bench/satlib/flat200-479 -j 4 -restart=glucose -reduce=lbd
```

指定した組み合わせですべての問題を解き，答えを C++ 版 MiniSat の答え（`bench/compare/<set>.tsv` があればそこから）か，`uf`/`uuf` の命名の慣習と比べます．問題ごとの統計は `bench/components/<set>_<options>.tsv` に書かれ，答えが誤っているかソルバーが失敗すると 0 以外で終了します．すべての組み合わせの比較は [components.ja.md](components.ja.md) にあります．
