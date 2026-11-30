[English](verification.md) | **日本語**

# 検証

oxisat は互いに独立した 3 つの方法で検査しています．Rust のテスト（答え，モデル，学習節，証明を組み込みの基準と照らし合わせる），C++ 版 MiniSat 2.2.0 のコアソルバーとのインスタンスごとの比較（探索の統計が一致しなければならない），証明の検査（DRAT は drat-trim，LRAT は lrat-check）です．前処理（`-pre`）も同じやり方で C++ 版 MiniSat 2.2.0 の `simp` のソルバーと比べています．

まとめると，**既定の探索は MiniSat の core のソルバーと一致し，`-pre` を付けた探索は MiniSat の `simp` のソルバーと一致します．消去した変数の復活は MiniSat に無い拡張です**（MiniSat に比べる相手が無いので，基準 DPLL と前処理なしの oxisat に照らして検査しています）．

## テスト

```bash
cargo test                                   # unit, edge-case, CLI, differential, learning, stress, DRAT, LRAT
cargo test --release -- --include-ignored    # also the slow SATLIB proof tests
cargo clippy --all-targets -- -D warnings
```

| ファイル | 検査する内容 |
|---|---|
| `tests/differential.rs` | ランダム 3-SAT 1,000 問（変数 20–50，節数 = round(4.26 × 変数の数)，種は固定）を oxisat，組み込みの基準 DPLL（`oxisat::reference`），[splr](https://crates.io/crates/splr) で解き，3 つの答えが一致することと，すべてのモデルが全節を満たすことを確かめる．さらに変数 60–100 の 300 問を splr とだけ比べる |
| `tests/learning.rs` | 学習節 `C` はどれも入力から導かれる（基準 DPLL で `CNF ∧ ¬C` が UNSAT になる）ことを，変数 20–40 の 300 問で，最小化の各モードについても確かめる |
| `tests/stress.rs` | リスタート，削減，単純化，ガベージコレクションが絶えず起きるオプションで解き，答えを基準 DPLL と splr に照らす．これらの処理が実際に走ったことも assert する．デバッグビルドでは，ガベージコレクションのたびに節データベースの不変条件も検査する |
| `tests/drat.rs` | UNSAT の証明はすべて，テキストとバイナリの両方で，`tests/common` の小さな前向き RUP 検査器で検査する．証明の有無で答えと統計が同じであることを確かめる．drat-trim があれば，一部の証明（と CLI の証明）を drat-trim でも検査する |
| `tests/lrat.rs` | LRAT 証明．UNSAT の証明はすべて，テキストとバイナリの両方で（両者は同じステップでなければならない），`tests/common/lrat.rs` の小さな LRAT 検査器で検査する．この検査器は `lrat-check` と同じ規則でヒントをたどるが，ヒントが衝突に至らずに終わるステップはすべて拒む（例外は，ピボットの否定がどの節にも現れたことのない，ヒントの無い RAT のステップだけ）．LRAT の有無で答えと統計が同じであることも確かめる．しきい値のランダム 3-SAT を，`ccmin_mode` 0・1・2，ランダムな決定，リスタート・削減・GC を頻繁に起こすオプション，ほかの 7 つのコンポーネントの組み合わせ，前処理（既定，`asymm` と `grow`，`rcheck`，前処理がよく働く幅の混ざった CNF）で解く．手で作った問題（節を加える途中で UNSAT になる，入力に空節がある，空節や単位節まで短くなる，リテラルが重複する，矛盾の後にも節がある）．入力節の ID，予約数，panic（DRAT と LRAT の併用，節の後の `set_lrat`，復活）．改ざんした証明（ヒントを 1 つずつ消したもの，衝突節を先頭に移したもの）を拒むこと．ヒントに未割り当てのリテラルが 2 つ残るものは `lrat-check` も拒む．選択変数・モデルの列挙・`minimize_core` の後の反駁．仮定が原因の UNSAT では空節を書かない．`lrat-check` があれば（`LRAT_CHECK`，または `bench/drat-trim/lrat-check`），ライブラリと CLI の証明をそれでも検査する |
| `tests/components.rs` | 既定以外の 7 つのコンポーネントの組み合わせに，差分・学習節の健全性・ストレス・DRAT の検査を同じように行う |
| `tests/budget.rs` | `solve_limited`: 衝突数の予算・伝播数の予算・時間の予算・別スレッドからの中断で止まった後も，ソルバーは `okay` のままで，モデルと `conflict` は空，続けて呼べば正しい答えに達する（仮定つきでも）．止まったときに空節は書かれず，後の呼び出しで完了した反駁は RUP 検査器と drat-trim（`DRAT_TRIM`，または `bench/` の下のもの）を通る．制限が無ければ答えと統計が `solve_with` と一致する |
| `tests/reset.rs` | 何も学習しなかった問い合わせの後に `reset_heuristic` と `reset_phases` を呼ぶと，次の探索は答え・決定・衝突・伝播の回数まで新しいソルバーと一致する．`Vsids` と `Vmtf`，`rnd_init_act` とランダムな決定の有無のそれぞれで確かめ，戻さなければいずれかの場合で食い違うことも確かめる．学習節は残り，`BranchHeuristic::reset` を上書きしないヒューリスティックは状態を保つ |
| `tests/fixed.rs` | `fixed_value`／`fixed_literals`: `add_clause` のたびに，確定したリテラルがそれまでの節の単位伝播の閉包（素朴な伝播器で計算）とちょうど一致し，その伝播が矛盾するときに限りソルバーが UNSAT になる．解いても確定したリテラルは増えるだけで，どれも節集合から導かれる（基準 DPLL）．仮定は確定しない |
| `tests/core.rs` | `minimize_core`: コアは仮定の部分集合で，UNSAT で，極小である（どのリテラルを外しても残りが SAT になることを基準 DPLL で確かめる）ことを，ランダムな 300 問で確かめる．SAT のときに限り `None`，節集合が UNSAT なら空のコア．予算のもとでは，確認が止まったリテラルを残して `minimal: false` を返す |
| `tests/enumerate.rs` | `enumerate_models`／`models`: 射影の有無・仮定の有無のそれぞれで，見つかるモデルが総当たりの列挙と一致し，どれも 1 度だけ見つかる．列挙の後（止めた列挙の後も）解は元に戻る．証明を出力していても，列挙の後に見つけた UNSAT の答えの証明が drat-trim の後ろ向きモードと前向きモード（`-f`．すべての補題を検査）で VERIFIED になる．選択変数で節を有効・無効にできる |
| `tests/progress.rs` | `set_progress`: 3 つのコンポーネントの組み合わせで，答えと統計がシンクの無いときと一致する．各呼び出しの衝突 100，250，475，…回目の後に行が出て，`solve_start` と `solve_end` の間に収まる（止まった呼び出しでも） |
| `tests/simp.rs` | 前処理: オプションの組（既定，`eliminate(true)`，`asymm`，`rcheck`，制限なしの `grow`，消去なし，ガベージコレクションを毎回起こすもの）ごとにランダムな小さい CNF 400 問を解き，答えが基準 DPLL と一致し，すべてのモデルが（消去した変数も含めて）元の節を満たす．`solve` が自分で消去するとき．凍結した変数を仮定にして何度も解くと，前処理なしのソルバーと答えが一致し，復活は起きない．消去した変数を仮定や新しい節に使うと復活し（手で作った鎖の例で再帰的な復活も確かめる），答えは前処理なしと一致する．証明のシンクがあるときの復活は panic する．`models` と `minimize_core` はモデルの集合（総当たりとも一致）と極小コアが前処理なしと同じで，凍結の状態を元に戻す．予算と中断フラグで止まり，続けられる．UNSAT の証明はすべて RUP 検査器を通り，ライブラリの証明 40 個（後ろ向きと `-f`）と `oxisat -pre --proof` の証明を drat-trim が検証する．`-pre` の出力行，JSON のメンバー，オプションの範囲 |
| `tests/edge_cases.rs`，`tests/cli.rs` | ソルバーとパーサの境界的な場合，バイナリの出力形式と終了コード，`-time-limit`，`-verb` の各段（レベル 1 が既定の出力），`-stats-json` のファイル（パースして `c` 行と比べる） |

splr は開発時の依存（dev-dependency）にすぎません．SATLIB のファイルや drat-trim，lrat-check を使うテストは `bench/` の下を探し，なければメッセージを出して飛ばします．

## `bench/` に置く外部ツール

スクリプトは `bench/` の下に次のものがあることを前提にします（`bench/` は gitignore されているので，ここに置いたものはコミットされません）．

| パス | 中身 | 入手方法 |
|---|---|---|
| `bench/satlib/<set>/` | SATLIB のベンチマーク問題 | `scripts/fetch-satlib.sh`（後述） |
| `bench/minisat-2.2.0/core/minisat_release` | C++ 版 MiniSat 2.2.0 のコアソルバー | MiniSat 2.2.0 のソースのリリースを `bench/minisat-2.2.0` に展開し，`MROOT` にそのディレクトリを設定して `core/` で `make r` を実行し，リリース版のバイナリを作る．最近のコンパイラでは 2.2.0 のソースに移植性のための小さな修正が 2 つ要ることがある（`core/SolverTypes.h` の `mkLit` の `friend` 宣言に付いた既定引数と，macOS の `utils/System.cc` に欠けている `memUsedPeak`）．どちらも探索には影響しない．別の場所のバイナリを使うときは `MINISAT_CPP=<path>` で `compare-minisat.sh` に指定する |
| `bench/minisat-2.2.0/simp/minisat_release` | C++ 版 MiniSat 2.2.0 の `simp` のソルバー（変数消去） | 同じソースツリーで，`MROOT` を設定して `simp/` で `make r` を実行する．別の場所のバイナリを使うときは `MINISAT_SIMP_CPP=<path>` で `compare-minisat-simp.sh` に指定する |
| `bench/minisat-simp-stats/minisat_simp_stats` | 同じ `simp` のソルバーで，消去した変数の数を出力するもの | `simp/Main.cc` の写しの，各 `printStats(S);` の後に `printf("eliminated vars       : %d\n", S.eliminated_vars);` を足し，`simp` のビルドのオブジェクトと一緒にコンパイル・リンクする（`g++ -O3 -D NDEBUG -D __STDC_LIMIT_MACROS -D __STDC_FORMAT_MACROS -I<minisat> -c Main.cc` の後，`simp/SimpSolver.or`，`core/Solver.or`，`utils/Options.or`，`utils/System.or` と `-lz` でリンクする）．探索には手を入れず，行を足すだけ．`compare-minisat-simp.sh` はこれがあればこちらを使う |
| `bench/drat-trim/drat-trim` | 証明検査器 drat-trim | drat-trim を `bench/drat-trim` に clone し，`make` でビルドする |
| `bench/drat-trim/lrat-check` | drat-trim のリポジトリにある LRAT 検査器 | 同じ `make` でビルドされる（`lrat-check.c`）．別の場所のものを使うときは `LRAT_CHECK=<path>` で `check-lrat.sh` と `tests/lrat.rs` に指定する |
| `bench/lrat-check-strict/lrat-check` | «ヒントが衝突に至らずに終わる空節» を拒むよう 1 行足した `lrat-check`（[後述](#scriptscheck-lratsh-lrat-証明)） | `lrat-check.c` を写し，`checkClause` の `if (RATs == 0)` の分岐の先頭に `if (size == 0) return FAILED;` を足して，`gcc -std=c99 -O2` でビルドする |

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

### `scripts/check-lrat.sh`: LRAT 証明

```bash
scripts/check-lrat.sh bench/satlib/uuf50-218 -j 8
scripts/check-lrat.sh bench/satlib/uuf100-430 --binary -pre
LRAT_CHECK=bench/lrat-check-strict/lrat-check scripts/check-lrat.sh bench/satlib/aim
```

`check-drat.sh` と同じことを `--lrat` と `lrat-check` で行います．各問題について，証明なしで解き，`--lrat` を付けてもう一度解き，答えと衝突・決定・伝播の回数が等しいことを求め，UNSAT なら `lrat-check <cnf> <proof>` が `c VERIFIED` を出力して 0 で終わることを求めます．`lrat-check` はテキスト形式しか読まないので，バイナリの証明（`--binary`）はスクリプト内の小さな Perl のデコーダで先にテキストに戻します．検査器には問題のファイルそのもの（SATLIB の `%` 以降を除いたもの）を渡します．入力節の ID はその節の位置です．結果は `bench/lrat/<set>.tsv` に書かれます．

**`lrat-check` の弱点．** `lrat-check` は，ヒントが衝突に至らずに終わるステップでも，そのステップの先頭のリテラルの否定がそれまでどの節にも現れていなければ受け付けます（融合の相手が無い RAT のステップ）．選択変数の節が通るのはこのためで，空でない節については健全です．しかしこの規則は先頭のリテラルを持たない空節にも当てはまるので，`lrat-check` は «ヒントが衝突に至らずに終わる空節» を受け付けてしまいます．`n` 個の節からなるどんな CNF も，`n+1 0 0` の 1 行だけの証明で «VERIFIED» になります．したがって `lrat-check` の `c VERIFIED` だけでは十分ではありません．`tests/common/lrat.rs` の検査器はこうしたステップを拒み，`bench/lrat-check-strict/lrat-check`（上の表の 1 行の修正）も拒みます．以下の証明はすべて，元の `lrat-check` と修正した `lrat-check` の両方で検査しました．

既定のオプションと `-pre` での結果です（UNSAT の問題を含む SATLIB のセットすべて．SAT だけのセット ais，blocksworld，logistics，flat200-479 も走らせ，回数は一致し，検査する証明はありません）．どの行も，ソルバーの失敗は無く，証明の有無で答えと回数は一致し，`lrat-check` の警告は 0 で，修正した検査器でも VERIFIED の数は同じです（テキスト，既定と `-pre`）．

| セット | オプション | VERIFIED（テキスト） | VERIFIED（バイナリ） | LRAT あり／なしの求解時間（テキスト） | 証明の平均の大きさ テキスト／バイナリ | `lrat-check` の時間（合計，テキスト） |
|---|---|---|---|---|---|---|
| uuf50-218 | — | 1000/1000 | 1000/1000 | 1.10 | 4.3 KiB / 2.1 KiB | 8.6 s |
| uuf50-218 | `-pre` | 1000/1000 | 1000/1000 | 1.06 | 4.4 KiB / 2.1 KiB | 8.2 s |
| uuf100-430 | — | 1000/1000 | 1000/1000 | 1.14 | 44.2 KiB / 21.7 KiB | 8.8 s |
| uuf100-430 | `-pre` | 1000/1000 | 1000/1000 | 1.13 | 44.2 KiB / 21.7 KiB | 8.9 s |
| uuf250-1065 | — | 100/100 | 100/100 | 1.25 | 82.3 MiB / 38.3 MiB | 134.0 s |
| uuf250-1065 | `-pre` | 100/100 | 100/100 | 1.26 | 78.0 MiB / 36.3 MiB | 121.5 s |
| aim（UNSAT 24 問） | — | 24/24 | 24/24 | 1.07 | 4.2 KiB / 2.0 KiB | 0.2 s |
| aim（UNSAT 24 問） | `-pre` | 24/24 | 24/24 | 1.09 | 5.8 KiB / 2.7 KiB | 0.2 s |

`-pre -asymm`（テキスト）でも同じ数，1000/1000，1000/1000，100/100，24/24 が VERIFIED になります．求解時間は 12 問ずつ並列に走らせた合計なので，競合の分を含みます．uuf250-1065 の証明（テキストで 1 問あたり最大 211 MiB）はディスクにも負荷をかけます．

**LRAT を使わなければ，探索は変わらず，速さも同じです．** LRAT のコードを入れた状態で証明なしに `scripts/compare-minisat.sh` を走らせると，12 セット 5,387 問すべてで衝突・決定・伝播の回数が一致します．1 つ前のコミットのバイナリと，ほかに負荷の無い 1 台のマシンで問題ごとに交互に走らせると，経過時間の合計の比（新／旧）は uf250-1065（100 問）で 0.999，uuf250-1065 の最初の 34 問で 1.010 で，衝突の回数はすべて一致しました．

### `scripts/compare-components.sh`: ほかのコンポーネントの組み合わせ

```bash
scripts/compare-components.sh bench/satlib/flat200-479 -j 4 -restart=glucose -reduce=lbd
```

指定した組み合わせですべての問題を解き，答えを C++ 版 MiniSat の答え（`bench/compare/<set>.tsv` があればそこから）か，`uf`/`uuf` の命名の慣習と比べます．問題ごとの統計は `bench/components/<set>_<options>.tsv` に書かれ，答えが誤っているかソルバーが失敗すると 0 以外で終了します．すべての組み合わせの比較は [components.ja.md](components.ja.md) にあります．
