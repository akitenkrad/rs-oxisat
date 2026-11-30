[English](library.md) | **日本語**

# ライブラリ

クレート `oxisat`（ライブラリ名も `oxisat`）は，ソルバー，そのオプションと統計，DIMACS パーサ，モデル検査，DRAT と LRAT の証明の出力，差し替え可能なコンポーネントを公開しています．依存クレートはありません．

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
| `fixed_value(Lit)`，`fixed_literals()` | 決定レベル 0 で確定した値（MiniSat には無い）．[レベル 0 で確定した値](#レベル-0-で確定した値) を参照 |
| `new_selector()`，`add_clause_with_selector(s, &[Lit])`，`release_selector(s)` | 選択変数を仮定している間だけ成り立ち，後から恒久的に無効にできる節（MiniSat には無い）．[選択変数](#選択変数) を参照 |
| `minimize_core(&[Lit])`，`minimize_core_limited(&[Lit])` | 仮定のうち極小の UNSAT な部分集合（MiniSat には無い）．[極小コア](#極小コア) を参照 |
| `enumerate_models(&[Lit], projection, limit)`，`models(&[Lit], projection)` | 阻止節によるモデルの列挙．射影も指定できる（MiniSat には無い）．[モデルの列挙](#モデルの列挙) を参照 |
| `enable_preprocessing(SimpOptions)`，`eliminate(turn_off)`，`freeze(v)`，`thaw(v)`，`is_eliminated(v)` | 変数消去．MiniSat 2.2 の `SimpSolver` にあたる（既定では off）．[前処理](#前処理変数消去) を参照 |
| `model()` | 最後に成功した `solve` または `solve_with` の割り当て．変数で添字づけされる（前処理を使うときは消去した変数も含む） |
| `stats()` | `Stats`: 決定，ランダムな決定，伝播，衝突，学習節とそのリテラル，リスタート，削減，削除した学習節，ガベージコレクションの回数（`solve` の呼び出しをまたいで累積する）．`Stats::to_json()` で JSON にできる |
| `set_progress(sink)` | 探索中の進捗報告．MiniSat の `-verb=1` の表にあたる．[進捗表示](#進捗表示) を参照 |
| `set_proof(sink)`，`set_lrat(sink, n)` | DRAT 証明，または LRAT 証明（両方は不可）．[DRAT 証明](#drat-証明) と [LRAT 証明](#lrat-証明) を参照 |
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

`solve_limited(&assumptions)` は，次の 4 つの制限のもとでの `solve_with` です．どれも既定では無効です．

| メソッド | 意味 | MiniSat |
|---|---|---|
| `set_conflict_budget(Option<u64>)` | `solve_limited` の 1 回の呼び出しで使ってよい衝突数．`None` は無制限 | `setConfBudget` |
| `set_propagation_budget(Option<u64>)` | 1 回の呼び出しで使ってよい伝播数（`Stats::propagations` の数え方） | `setPropBudget` |
| `set_time_budget(Option<Duration>)` | 1 回の呼び出しで使ってよい壁時計の時間 | —（拡張） |
| `budget_off()` | 3 つの予算を `None` にする | `budgetOff` |
| `conflict_budget()`，`propagation_budget()`，`time_budget()` | 現在の予算 | |
| `interrupt_handle()` | `InterruptHandle`（`Clone + Send + Sync`）．その `interrupt()` で別のスレッドから探索を止める | `interrupt`（`asynch_interrupt`） |
| `clear_interrupt()`，`InterruptHandle::clear()` | フラグを下ろす | `clearInterrupt` |
| `solve_limited(&[Lit])` | `Some(Sat)`，`Some(Unsat)`，制限に達したら `None` | `solveLimited`（`l_Undef`） |

予算は **`solve_limited` の各呼び出しの開始時点から** 数えます．どの呼び出しも予算をまるごと使え，止まった探索はもう一度呼ぶだけで続けられます．MiniSat の `setConfBudget(x)` は呼ばれた時点の `conflicts + x` を記録するので，次に設定し直すまで，その後の呼び出しが予算を共有します．各呼び出しの直前に予算を設定する（ふつうの使い方）なら両者は一致します．制限は MiniSat と同じ箇所，つまり各決定の前と各リスタートの後で確かめるので，連続して起きた数回の衝突の分だけ，衝突数の予算を超えることがあります．

時間の予算は呼び出しの開始時点から `std::time::Instant` で測り，時計はこれと同じ箇所で読みます（時間の予算を設定したときだけ）．衝突が長く続いたり，1 回の単位伝播が長かったりすると，その分だけ超えることがあります．`add_clause` や `simplify` にかかる時間は制限しません．MiniSat のソルバー自体には時間の制限が無く，`main` が `setrlimit`（`-cpu-lim`）でプロセス全体の CPU 時間を制限します．

`None` が返った後，ソルバーは決定レベル 0 に戻っており，`okay()` のままです．`model()` と `conflict()` は空で，証明に空節は書きません．学習節・活性度・保存した位相は残り，`stats()` には止まるまでの仕事が含まれます．次の呼び出しはその状態から続けます．ただし，どの呼び出しとも同じく，予算・リスタートの列・学習節の上限は新しくなります．予算がなくフラグが下りていれば，`solve_limited` は `solve_with` とまったく同じに探索し，統計も一致します．

`solve()` と `solve_with()` は必ず答えを出します．予算もフラグも見ず，そのまま残します（MiniSat の `solve` は最初に `budgetOff()` を呼びます）．中断フラグは，MiniSat と同じく下ろすまで上がったままなので，その間 `solve_limited` はすぐに `None` を返します．ソルバーを複製すると，複製は自分専用のフラグを持ちます．

時間の上限は `set_time_budget(Some(duration))` で設定します．フラグを上げるスレッドでも同じことが外からでき，こちらは予算を見ない呼び出しも止められます．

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

### レベル 0 で確定した値

`fixed_value(lit)` は，ソルバーが `lit` の変数を決定レベル 0 で割り当てていれば `Some(true)` か `Some(false)`，そうでなければ `None` を返します．`fixed_literals()` はそれらのリテラルを割り当てた順に並べたもの（トレイルのレベル 0 の部分）です．どれも節集合から導かれます．

呼び出しの間，ソルバーはレベル 0 にあり，レベル 0 の割り当ては単位伝播について閉じています．`add_clause` は単位節（またはレベル 0 の値で 1 リテラルに縮んだ節）を割り当て，返る前に伝播します．未割り当てのリテラルを 2 つ以上持つ節は，その後の割り当てが無い限り単位節にならず，その割り当てもまた伝播されます．したがって，加えたばかりの単位節とその帰結はすぐに見え，伝播だけを走らせる呼び出しは要りません．この集合は増えるだけです．増えるのは，単位節を加えたときと，`solve`・`solve_with`・`solve_limited` が単位節を学習したとき（止まった呼び出しや，仮定のせいで UNSAT になった呼び出しでも）です．仮定とそこから導かれるものは確定しません．`simplify` は新しく何も確定させません．`okay()` が `false` になった後は節集合が UNSAT なので，この一覧は矛盾が見つかるまでに割り当てたものにすぎません．前処理を使うときは，消去した変数について `fixed_value` は `None` です（[前処理](#前処理変数消去) を参照）．

```rust
use oxisat::Solver;

let mut s = Solver::new();
let (a, b, c) = (s.new_var(), s.new_var(), s.new_var());
s.add_clause(&[a.neg_lit(), b.pos_lit()]); // a → b
s.add_clause(&[b.neg_lit(), c.neg_lit()]); // b → ¬c
s.add_clause(&[a.pos_lit()]); // すぐに伝播される
assert_eq!(s.fixed_literals(), &[a.pos_lit(), b.pos_lit(), c.neg_lit()]);
assert_eq!(s.fixed_value(c.pos_lit()), Some(false));
```

### 選択変数

選択変数（activation literal）は，守りたい節に否定で加える新しい変数です．これで節を呼び出しごとに有効にでき，後で恒久的に取り除けます．

- `new_selector()` が変数を作り，その正リテラル `s` を返す．
- `add_clause_with_selector(s, &lits)` が `¬s ∨ lits` を加える．
- 呼び出しの仮定に `s` を入れれば守られた節が成り立つ．入れなければ節は縛りにならない（ソルバーは `s` を偽にできる）．
- `release_selector(s)` が単位節 `¬s` を加え，守られた節をすべて恒久的に充足させる．その後 `simplify` がそれらを取り除く．

選択変数はこれらのメソッドを通してだけ使います（節には否定で，仮定には正で）．そうすれば `s` を含む節は無いので，守られた節も最後の `¬s` も `¬s` について RAT です．証明のシンクがあれば，どちらのメソッドもその節を `¬s` を先頭にして補題として証明に書くので，選択変数を使うソルバーが書いた証明も元の CNF に対して検査を通ります（drat-trim の後ろ向き・前向きの両モード）．

```rust
use oxisat::{SolveResult, Solver};

let mut s = Solver::new();
let x = s.new_var();
let sel = s.new_selector();
s.add_clause_with_selector(sel, &[x.pos_lit()]); // sel を仮定している間は x
assert_eq!(s.solve_with(&[sel, x.neg_lit()]), SolveResult::Unsat);
assert_eq!(s.solve_with(&[x.neg_lit()]), SolveResult::Sat); // 仮定しなければ縛りにならない
s.release_selector(sel); // 恒久的に無効
```

### 極小コア

`conflict()` は，節集合と合わせると UNSAT になる仮定の部分集合を示しますが，極小とは限りません．`minimize_core(&assumptions)` はそれを縮めます．仮定のもとで解き，衝突節に現れる仮定を取り出し，1 つずつ外していきます（削除法）．外しても残りが UNSAT なら，そのリテラルを捨て，候補を新しい衝突節に現れるものに絞ります．外すと残りが SAT になるなら残します．コアは縮むだけなので，そのリテラルは以後も必要なままです．結果は極小コア（どのリテラルを 1 つ外しても節集合が充足可能になる）ですが，最小とは限りません．呼び出す `solve_with` は，最初の衝突節のリテラル数に 1 を足した回数以下です．仮定のもとで充足可能なら `None`，仮定が無くても UNSAT なら `Some(vec![])` を返します．リテラルは `assumptions` の順に並びます．節集合は変わりません（学習節が増えるだけです）．

`minimize_core_limited(&assumptions)` はすべての呼び出しを `solve_limited` で行い，予算と中断フラグのもとで動きます．戻り値は `CoreResult` で，最初の呼び出しが止まれば `Unknown`，充足可能なら `Sat`，それ以外は `Unsat { core, minimal }` です．確認が止まったリテラルは残し，そのとき `minimal` は `false` になります．

```rust
use oxisat::Solver;

let mut s = Solver::new();
let (a, b, c, d) = (s.new_var(), s.new_var(), s.new_var(), s.new_var());
s.add_clause(&[a.neg_lit(), b.neg_lit()]); // ¬(a ∧ b)
s.add_clause(&[c.neg_lit(), d.neg_lit()]); // ¬(c ∧ d)
let core = s.minimize_core(&[a.pos_lit(), b.pos_lit(), c.pos_lit(), d.pos_lit()]).unwrap();
assert!(core == [a.pos_lit(), b.pos_lit()] || core == [c.pos_lit(), d.pos_lit()]);
```

### モデルの列挙

`enumerate_models(&assumptions, projection, limit)` は，仮定のもとでの節集合のモデルを，`projection` の変数（`None` なら列挙を始めた時点のすべての変数）の値で区別して，最大 `limit` 個（`None` ならすべて）返します．各モデルは `Vec<Lit>` で，列挙する変数ごとにモデルで真になるリテラルを，`projection` の順（または変数の順）に並べたものです．`models(&assumptions, projection)` は，これが集める反復子です．

モデルを 1 つ見つけるたびに，射影した変数上でのモデルの否定を阻止節として加えます．阻止節はこの列挙のために作った選択変数 `a` で守り，節は `¬a ∨ block` の形です．各呼び出しは与えた仮定の後に `a` を仮定します．反復子を捨てると（使い切ったかどうかによらず），`release_selector(a)` が `¬a` を加え，阻止節をすべて無効にします．ソルバーは元の解（元の変数上で）を取り戻し，学習した節は残ります．どの選択変数とも同じく，阻止節と `¬a` は RAT の補題として証明に書くので，証明を出力しているソルバーでも列挙を使えます．後で見つけた UNSAT の答えの証明も，元の CNF に対して検査を通ります．

列挙のたびに変数が 1 つ作られ，最後に偽に固定されます．後で射影なしで列挙すると，その変数もモデルに含まれます（リテラルは負）．

```rust
use oxisat::Solver;

let mut s = Solver::new();
let (a, b, c) = (s.new_var(), s.new_var(), s.new_var());
s.add_clause(&[a.pos_lit(), b.pos_lit()]); // a ∨ b
assert_eq!(s.enumerate_models(&[], Some(&[a, b]), None).len(), 3);
assert_eq!(s.enumerate_models(&[], Some(&[a, b, c]), None).len(), 6);
assert_eq!(s.enumerate_models(&[c.pos_lit()], Some(&[a, b, c]), Some(2)).len(), 2);
```

### 前処理（変数消去）

最初の節を加える前に `enable_preprocessing(SimpOptions::default())` を呼ぶと，MiniSat 2.2 の `simp/SimpSolver.cc` の前処理（SatELite のアルゴリズム）が有効になります．節の分配による変数消去，後方包摂，自己包摂による節の強化に加え，非対称分岐（`use_asymm`）と，導かれる節を加えない検査（`use_rcheck`）も選べます．**既定では off** です．前処理を使わないソルバーは `Option` のポインタを 1 つ持つだけで，MiniSat の core のソルバーとまったく同じ探索をします．

- `eliminate(turn_off)`（MiniSat の `eliminate`）: 決定レベル 0 で `simplify` を行い，続いて包摂・強化・消去を何も変わらなくなるまで繰り返します．節集合が UNSAT なら `false` です．変数は，未割り当てで，凍結されておらず，その変数の節を恒真でない融合節で置き換えても節の増加が `grow` 以下で，`clause_lim` より長い融合節ができないときに消去します．候補はコスト（2 つのリテラルの出現数の積）の小さい順に試します．`turn_off` を付けると出現リストを解放し，それ以降は前処理をしません（MiniSat の `turn_off_elim`）．消去した変数は消去したままです．
- `solve`・`solve_with`・`solve_limited` は，探索の前に `eliminate(false)` を実行します．その呼び出しの間，仮定の変数は凍結されます（MiniSat の `solve_` の `do_simp` と `extra_frozen`）．`set_simp_on_solve(do_simp, turn_off_simp)` で，MiniSat の `solve` の 2 つの引数と同じようにこれを変えられます．
- `freeze(v)`／`thaw(v)`（MiniSat の `setFrozen`）は，変数を消去させない／再び消去を許すものです．`is_frozen(v)`，`is_eliminated(v)` で状態を調べられます．
- SAT のときの `model()` は消去した変数も含みます．その値は，変数と一緒に取り除いた節から求めます（MiniSat の `extendModel`）．したがってモデルは元の節集合を満たします．
- `simp_stats()` は `SimpStats`（消去した変数，復活の回数，計算した融合節，非対称分岐で取り除いたリテラル，モデルの拡張のために取っておく節の大きさ）を返します．`SimpStats::to_json()` で JSON にできます．

| `SimpOptions` のフィールド | 既定値 | MiniSat のオプション |
|---|---|---|
| `use_elim` | true | `-elim` |
| `use_asymm` | false | `-asymm` |
| `use_rcheck` | false | `-rcheck` |
| `grow` | 0 | `-grow` |
| `clause_lim` | 20（−1 は無制限） | `-cl-lim` |
| `subsumption_lim` | 1000（−1 は無制限） | `-sub-lim` |
| `simp_garbage_frac` | 0.5 | `-simp-gc-frac` |

```rust
use oxisat::{SimpOptions, SolveResult, Solver};

let mut s = Solver::new();
s.enable_preprocessing(SimpOptions::default());
let (a, b, c) = (s.new_var(), s.new_var(), s.new_var());
s.freeze(a); // a will be used in assumptions
s.add_clause(&[a.pos_lit(), b.pos_lit()]);
s.add_clause(&[b.neg_lit(), c.pos_lit()]);
assert!(s.eliminate(false));
assert!(s.is_eliminated(b) || s.is_eliminated(c));
assert_eq!(s.solve_with(&[a.neg_lit()]), SolveResult::Sat);
```

**消去した変数の復活（MiniSat には無い）．** MiniSat は，消去した変数が再び使われないことを assert で前提にしています．oxisat は代わりに，CaDiCaL の `restore` と同じように，その変数を復活させます．対象は，節（`add_clause`，`add_clause_with_selector`），仮定，`models` の射影，`freeze` に消去した変数が現れたときです．消去のときに取り除いた節（両方の極性）を節集合に戻し，戻した節に含まれる消去済みの変数も再帰的に復活させ，モデルの拡張に使う節からその変数の分を除き，決定変数に戻します．復活した変数は凍結しないので，次の `eliminate` でまた消去されることがあります．ただし，仮定はその呼び出しの間，`models` の変数（とその選択変数）は列挙の間，`minimize_core` の仮定はその実行の間，`new_selector` の選択変数はずっと凍結します．射影なしの `models` はすべての変数を列挙するので，消去したすべての変数を復活させます．

**証明．** 証明のシンクがあるときは，融合節と強化した節を補題として（どちらも RUP です），消去や包摂で取り除いた節を削除として書きます．消去した変数ごとに，融合節を先に，削除を後に書きます．LRAT 証明では，融合節のヒントはレベル 0 で偽のリテラルの単位節と 2 つの元の節，自己包摂による強化のヒントは包摂する節（またはレベル 0 のリテラルの単位節）と強化される節そのもの，非対称分岐で短くした節のヒントは «節の残りを反駁した伝播の連鎖» です．復活は証明で正当化できないので，**証明のシンクがあるときに復活が必要になると，DRAT でも LRAT でも panic します**（メッセージにそう書いてあります）．後で節・仮定・射影に使う変数は，消去の前に `freeze` しておいてください．

**レベル 0 で確定した値．** 消去した変数について `fixed_value` は `None` です．変数を消去しても，その変数を含む学習節は（MiniSat と同じく）残るので，インクリメンタルに使っていると，そうした学習節がレベル 0 でその変数を割り当てることがあります．そのとき `fixed_literals()`（トレイルの一部）にはそのリテラルが現れます．このリテラルも節集合から導かれるものです．

### インクリメンタルな API と MiniSat との対応

| oxisat | MiniSat 2.2 | |
|---|---|---|
| `solve()`，`solve_with(&a)` | `solve()`，`solve(assumps)` | 探索は同じ．oxisat は予算を消さない |
| `solve_limited(&a)` | `solveLimited(assumps)` | `l_Undef` は `None` |
| `set_conflict_budget(Some(x))` | `setConfBudget(x)` | oxisat は呼び出しごと，MiniSat は設定した時点から |
| `set_propagation_budget(Some(x))` | `setPropBudget(x)` | 同上 |
| `budget_off()` | `budgetOff()` | |
| `interrupt_handle().interrupt()`，`clear_interrupt()` | `interrupt()`，`clearInterrupt()` | |
| `set_time_budget(Some(t))` | — | 拡張（MiniSat の `main` には CPU 時間の `-cpu-lim` がある） |
| `conflict()` | `conflict` | |
| `reset_heuristic()` | — | 拡張 |
| `reset_phases()` | — | 拡張 |
| `fixed_value(l)`，`fixed_literals()` | レベル 0 での `value(l)`，`trail`（非公開） | 拡張 |
| `new_selector()`，`add_clause_with_selector`，`release_selector` | `newVar()` と `addClause` を手で組む | 拡張（証明に RAT の補題を書く） |
| `minimize_core`，`minimize_core_limited` | — | 拡張 |
| `enumerate_models`，`models` | — | 拡張 |
| `set_progress(sink)` | `verbosity >= 1`（stdout に出力） | 同じ行を同じ時機に出す |
| `stats().to_json()` | — | 拡張 |
| `enable_preprocessing(opts)` | `Solver` の代わりに `SimpSolver` を使う | oxisat では明示的に有効にする．MiniSat の `simp` のバイナリは既定で前処理をする |
| `eliminate(turn_off)` | `eliminate(turn_off_elim)` | 同じ．中断フラグは `asynch_interrupt` と同じく処理を止める |
| `freeze(v)`，`thaw(v)` | `setFrozen(v, true)`，`setFrozen(v, false)` | `freeze` は消去済みの変数を先に復活させる |
| `is_eliminated(v)` | `isEliminated(v)` | |
| `set_simp_on_solve(do_simp, turn_off_simp)` | `solve` の引数 `do_simp`，`turn_off_simp` | 後の呼び出しへの設定 |
| 前処理ありの `solve_with(&a)` | `SimpSolver::solve(assumps)` | 仮定を呼び出しの間だけ凍結する（`extra_frozen`） |
| 前処理ありの `model()` | `extendModel` 後の `model` | |
| `simp_stats()` | `eliminated_vars`，`merges`，`asymm_lits` | 拡張（構造体で返す） |
| 消去した変数の復活 | —（assert） | 拡張．証明のシンクがあると（DRAT でも LRAT でも）panic する |
| `set_proof(sink)` | MiniSat 2.2 の DRUP パッチ（リリース版には無い） | DRAT．テキストまたはバイナリ |
| `set_lrat(sink, n)` | — | 拡張．LRAT．テキストまたはバイナリ |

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

`add_clause_with_selector` と `release_selector` で加えた節（したがってモデルの列挙の阻止節も）は，入力の CNF に含まれないので，追加として証明に書きます．これらは先頭のリテラルについて RAT です（[選択変数](#選択変数) を参照）．開始後にそれ以外の方法で加えた節は書きません．入力と同じく，検査器に渡す CNF に含める必要があります．前処理を使うときは，融合節と強化した節を補題として，前処理が取り除いた節を削除として書きます（[前処理](#前処理変数消去) を参照）．シンクがあるときに消去した変数を復活させようとすると panic します．

シンクのメソッド（`add`，`delete`，`flush`）は探索中に失敗しません．ライタは最初の I/O エラーを保持して `flush` で返すので，I/O の問題で探索が変わることはありません．証明の有無にかかわらず，探索とその統計は同じです．`has_proof()` はシンクが設定されているかを返し，`take_proof()` はフラッシュせずにシンクを取り外します．証明をメモリに集めたいときは `ProofSink` を自分で実装します．

## LRAT 証明

`Solver::set_lrat(sink, num_input_clauses)` で `LratSink` を設定すると，代わりに LRAT 証明を受け取ります．すべての節に ID があり，ソルバーが導いた節には «その節が単位伝播で導かれることを示す節の ID»（ヒント）が順に付きます．最後のヒントが衝突する節です．`lrat-check`（drat-trim のリポジトリにある）などの検査器はヒントをたどるだけで済みます．`LratWriter` はテキスト形式（`id lits 0 hints 0`，削除は `id d ids 0`）か，バイナリ形式（drat-trim や CaDiCaL と同じ，可変長整数の `a` / `d` レコード）で書き出します．

```rust
use std::fs::File;
use oxisat::{LratFormat, LratWriter, SolveResult, Solver};

let mut s = Solver::new();
let (a, b) = (s.new_var(), s.new_var());
let clauses = [[a.pos_lit(), b.pos_lit()], [a.pos_lit(), b.neg_lit()], [a.neg_lit(), b.pos_lit()], [a.neg_lit(), b.neg_lit()]];
// Before the first clause; the input clauses take the IDs 1..=4.
s.set_lrat(Box::new(LratWriter::new(File::create("out.lrat")?, LratFormat::Text)), clauses.len() as u64);
for c in &clauses {
    s.add_clause(c);
}
assert_eq!(s.solve(), SolveResult::Unsat);
s.flush_lrat()?; // reports the first write error, if any
drop(s.take_lrat()); // closes the file
```

**節の ID．** `add_clause` に渡した節には，呼び出しの順に 1，2，… と番号を振ります．ソルバーが捨てた節（恒真な節，レベル 0 で充足済みの節，ソルバーが UNSAT になった後に加えた節）も番号を 1 つ消費します．したがって DIMACS ファイルを順に読み込めば ID はファイル内の節の位置と一致し，検査器にはそのファイルをそのまま渡せます．導いた節には，書き出した順に `num_input_clauses + 1` から番号を振ります．`num_input_clauses` は後で加える節も含めたすべての入力節を覆う必要があります（多めでも構いません）．それより多くの入力節を加えると panic します．

**書き出すもの．**

| ステップ | ヒント |
|---|---|
| 学習節 | 必要なレベル 0 のリテラルの単位節，解析で消したリテラルの理由節（衝突解析と最小化の両方．`ccmin_mode` によらない）をトレイルの順に，最後に衝突節 |
| 決定レベル 0 で割り当てた各リテラルの単位節（割り当てた時点で書く） | 理由節のほかのリテラルの単位節，最後に理由節 |
| レベル 0 の値で短くなった入力節，またはリテラルが重複した入力節 | 取り除いたリテラルの単位節，最後に元の節（元の節はその後に削除する） |
| 融合節，強化した節（前処理） | [前処理](#前処理変数消去) を参照 |
| `add_clause_with_selector`，`release_selector` の節（したがって `models` の節も） | なし．`¬s` についての RAT のステップ．`s` を含む節は無いので，反対のリテラルを含む節も無い |
| 空節 | 衝突節のリテラルの単位節，最後に衝突節 |

取り除いた節（`reduce_db`，`simplify`，前処理による）は ID で削除します．ライタは連続する削除を 1 行にまとめます．仮定が原因の UNSAT では，DRAT と同じく空節を書きません．

`lrat-check` は，ヒントの無いステップを «先頭のリテラルの否定がそれまでどの節にも現れていない» ときに受け付けます．選択変数の節はこれに当たります．`models`，`minimize_core`，選択変数の節の後に書いた証明で確かめています（`tests/lrat.rs`）．

**決まり．**

- DRAT と LRAT は同時に使えません．DRAT のシンクがあると `set_lrat` が，LRAT のシンクがあると `set_proof` が panic します．
- `set_lrat` は最初の `add_clause` より前に呼びます（変数は先に作ってあっても構いません）．
- 消去した変数の復活は，DRAT と同じく panic します．
- LRAT の有無にかかわらず，探索とその統計は同じです．LRAT を有効にすると，各節がアリーナ上に ID 用の 2 語を余分に持ちます（ガベージコレクションの勘定には入れないので，回収は同じ時点で起きます）．無効なら何も持ちません．

`has_lrat()`，`flush_lrat()`，`take_lrat()` は DRAT のメソッドに対応します．証明をメモリに集めたいときは `LratSink`（`add(id, lits, hints)`，`delete(last_id, ids)`，`flush`）を自分で実装します．

## 進捗表示

`Solver::set_progress` で設定した `ProgressSink` は，MiniSat 2.2 が `verbosity >= 1` で出す表の行を，同じ時機に受け取ります．`solve` の呼び出しが始まると `solve_start`（MiniSat は見出しを出す），MiniSat の学習節の上限の調整が走るたびに衝突の後で `progress`（各呼び出しの衝突 100，250，475，812，…回目の後．`learntsize_adjust_start_confl` から始まり，間隔が `learntsize_adjust_inc` 倍ずつ伸びる），呼び出しが終わると（答えが出ても，止まっても）`solve_end` です．1 行（`Progress`）は，衝突数，レベル 0 で確定していない変数の数，問題節の数とそのリテラル数，学習節の上限（`LbdReduction` のように上限を持たない削減方針では `None`），学習節の数とそのリテラル数，MiniSat の `progressEstimate` を持ちます．時機はソルバー自身が数えるので，どの削減方針でも同じです．シンクは観察するだけで，シンクの有無にかかわらず探索は同じです．

`ProgressTable::new(writer, prefix)` は MiniSat の表を，各行の前に `prefix` を付けて書きます．既定のコンポーネントでは，同じ入力に対して C++ の MiniSat 2.2.0 と 1 文字違わず同じ行になります．コマンドラインの `-verb=2` は接頭辞 `"c "` でこれを使います．

```rust
use oxisat::{ProgressTable, Solver};

let mut s = Solver::new();
s.set_progress(Box::new(ProgressTable::new(std::io::stdout(), "")));
// ... 節を加えて解く．表は MiniSat と同じく stdout に出る ...
```

## 統計の JSON

`Stats::to_json()` は統計を 1 つの JSON オブジェクトとして返します．フィールドごとにフィールド名のメンバーを，宣言の順に並べます（`{"decisions":12,"rnd_decisions":0,...,"gcs":1}`）．コマンドラインの `-stats-json=<path>` は，これを答え・実行の規模・時間と合わせて書き出します（[cli.ja.md](cli.ja.md#統計の-json) を参照）．
