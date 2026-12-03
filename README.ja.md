<p align="center"><img src="docs/assets/hero.svg" width="100%"></p>

[English](README.md) | **日本語**

oxisat は，学習と研究のために純粋な Rust で書かれた CDCL SAT ソルバーです．既定の構成は [MiniSat 2.2](http://minisat.se/) の非公式な移植で，そのうえで部品を差し替えたり，機能を選んで足したりできます．MiniSat の作者とは関係ありません．既定の構成では C++ 版 MiniSat 2.2.0 とまったく同じ探索を行い，確認した SATLIB のすべてのインスタンスで，衝突・決定・伝播の回数が一致します．充足不能の DRAT 証明を出力でき，証明は drat-trim で検証できます．導いた節ごとにヒントを付けた LRAT 証明も出力でき，こちらは lrat-check で検証できます．決定ヒューリスティック（VSIDS / VMTF），リスタート方針（Luby / Glucose），学習節の削減（activity / LBD）は型パラメータとして差し替えられます．MiniSat の `simp` の前処理（変数消去）も選んで使えます（`-pre`）．使ったときの回数は C++ 版 MiniSat の `simp` のバイナリと一致します．C/C++ のコードやバインディングは使っておらず，ライブラリは依存クレートを持ちません．

## インストールとクイックスタート

```bash
cargo build --release
target/release/oxisat file.cnf          # or: target/release/oxisat < file.cnf
```

入力は DIMACS CNF です．答えは SAT competition の形式（`s SATISFIABLE` と `v` 行，または `s UNSATISFIABLE`）で出力され，終了コードは 10（SAT），20（UNSAT），1（エラー）です．`oxisat --help` から，オプションの一部を抜き出します．

```text
  --proof <path>, --proof=<path>  write a DRAT proof to <path>
  --proof-format text|binary      DRAT format (default: text)
  --lrat <path>, --lrat=<path>    write an LRAT proof to <path> (not with --proof)
  -branch=vsids|vmtf           decision heuristic (default: vsids)
  -restart=luby|glucose        restart policy (default: luby)
  -reduce=activity|lbd         learnt-clause reduction (default: activity)
```

ライブラリとして使う場合（クレート名もライブラリ名も `oxisat` です）:

```rust
use oxisat::{SolveResult, Solver};

let mut s = Solver::new(); // MiniSat 2.2's components and defaults
let (a, b) = (s.new_var(), s.new_var());
s.add_clause(&[a.pos_lit(), b.pos_lit()]);
s.add_clause(&[a.neg_lit()]);
assert_eq!(s.solve(), SolveResult::Sat);
```

## ドキュメント

- [コマンドライン](docs/cli.ja.md): すべてのオプション，出力行，出力の詳しさ，統計の JSON，終了コード
- [ライブラリ](docs/library.ja.md): `Solver`，`SolverOptions`，前処理（変数消去），仮定，予算つき解法（衝突・伝播・時間）とヒューリスティックの初期化，確定した値，選択変数，極小コアとモデルの列挙，証明，進捗表示，コンポーネントの選び方
- [アーキテクチャ](docs/architecture.ja.md): モジュール構成，節アリーナ，監視リテラル，コンポーネントの呼び出し点，unsafe コード
- [コンポーネント](docs/components.ja.md): 3 つのトレイト，その実装と比較
- [検証](docs/verification.ja.md): テスト，C++ 版 MiniSat との一致，DRAT と LRAT の検査
- [ベンチマーク](docs/benchmarks.ja.md): 再実装の各段階の計測結果

## ライセンス

MIT ライセンスです．[LICENSE](LICENSE) を参照してください．oxisat は MiniSat の移植なので，ライセンスファイルには oxisat 自身の著作権表示に加えて，MiniSat の元の著作権表示（Niklas Een，Niklas Sorensson）を収めています．
