# Trench

**Trench** は、コーディングエージェント（AI）が Web UI/UX を実装する際に「視覚を持たないこと」に起因して発生する配置不良（UI Slop）を、**実ブラウザ描画の空間幾何に基づく 7 次元評価ベクトル（Trench Vector v1）と空間差分診断（Spatial Faults）**へ決定論的に変換することで根本解決する評価エンジン・CLI・MCP サーバー・Agent Skill です。

[![CI](https://github.com/deshihito/Trench/actions/workflows/ci.yml/badge.svg)](https://github.com/deshihito/Trench/actions/workflows/ci.yml)
[![Release](https://github.com/deshihito/Trench/actions/workflows/release.yml/badge.svg)](https://github.com/deshihito/Trench/releases)
[![License: MIT](https://img.shields.io/badge/License-MIT-blue.svg)](./LICENSE)

## 背景と既存アプローチとの違い

AI コーディングエージェントによる UI 実装には以下の構造的課題がありました。

| アプローチ | 代表例 | 限界・課題 | Trench の解決策 |
| :--- | :--- | :--- | :--- |
| **静的コード / トークン Lint** | 静的 AST リンター・事前プロンプト型 UI Skill | 実描画を行わないため、文字数超過による折り返し衝突、フォント描画後の数 px 軸ズレ、モバイル幅での横溢れを検出できない | Headless Chromium の計算済みレイアウト木（`DOMSnapshot.captureSnapshot`）から実座標を直接計測 |
| **Accessibility Tree (AXTree)** | AXTree 系ブラウザ MCP | 意味構造は取れるが、Bounding Box・余白・重なり・視覚的重心などの空間幾何情報が欠落する | 2D R-tree 空間インデックス上で衝突面積・1〜8px ニアミス軸ズレ・余白分散・視覚重心を定量演算 |
| **スクリーンショット + VLM** | 画像マルチモーダル評価 | トークン消費とレイテンシが大きい割に、数 px の軸ズレや基準グリッド剰余誤差の検出が不安定 | 1回のレスポンス約 300〜800 トークンの決定論的 JSON ベクトルと px 単位の修正ヒントへ圧縮 |
| **Playwright 系離散ルール Lint** | Node + Playwright ベース UI リンター | Node / Playwright ランタイム依存が重く、連続値ベクトルや MCP セッション内の前後差分（`Δv`）管理を持たない | **外部依存クレート 0（Pure Rust `std`）** の単一高速バイナリ＋セッション差分機能付き `trench-mcp` |

## アーキテクチャ構成

- **`crates/trench-core`**: Pure Rust `std` のみで実装された RFC 8259 JSON パーサ、RFC 6455 WebSocket クライアント、CDP `DOMSnapshot.captureSnapshot` カラム型デコーダ、ノイズ除去付き安定 CSS セレクタ逆引き生成器、STR 2D R-tree 空間インデックス、7 次元ベクトル評価エンジン、およびゼロプローズ規制コンポーネント合成エンジン（`compose`）。
- **`crates/trench-cli` (`trench`)**: ローカル開発・ゼロプローズ UI 合成・CI 品質ゲート用の CLI（`trench check` / `trench diff` / `trench catalog` / `trench compose`）。
- **`crates/trench-mcp` (`trench-mcp`)**: MCP（`2024-11-05`）準拠の stdio JSON-RPC 2.0 サーバー。セッション内スナップショット履歴を保持し、`trench_evaluate`・`trench_diff`・`trench_catalog`・`trench_compose` の 4 ツールでゼロプローズ UI 合成と自律修正ループを駆動。
- **`skills/trench-layout/SKILL.md`**: エージェントに「UI 実装 → `trench_evaluate` → `faults` 修正 → `trench_diff` で退行ゼロ確認」の4ステップを徹底させるポータブル Agent Skill。

## Trench Vector v1（7 次元評価ベクトル）と実機ベンチマーク

Desktop（`1280x800`）・Tablet（`768x1024`）・Mobile（`390x844`）の標準3ビューポートを横断計測し、ボトルネック感度付き重み付けモデルで総合スコア `overall`（合格閾値デフォルト `0.85`）を算出します。

Headless Chromium 156 を用いたゴールデン UI フィクスチャ全 7 ペア（`tests/fixtures/slop/` vs `tests/fixtures/clean/`）の実測分離結果は以下の通りです。

| シナリオ / 次元キー | 評価対象 | Slop 実測値 (`overall` / 次元) | Clean 実測値 (`overall` / 次元) | 品質ゲート判定 (`min 0.85`) |
| :--- | :--- | :---: | :---: | :---: |
| `01` **`collision_free`** | 要素間の不正 AABB 衝突・親 `overflow` 文字切れ | `0.03` (`0.00`) | `0.99` (`1.00`) | Slop `FAIL(1)` / Clean `PASS(0)` |
| `02` **`alignment`** | 近傍クラスタリングによる 1〜8px 微小軸ズレ | `0.78` (`0.58`) | `1.00` (`1.00`) | Slop `FAIL(1)` / Clean `PASS(0)` |
| `03` **`rhythm_consistency`** | 基準グリッド（4px/8px）適合率・兄弟ギャップ分散 | `0.44` (`0.00`) | `1.00` (`1.00`) | Slop `FAIL(1)` / Clean `PASS(0)` |
| `04` **`visual_hierarchy`** | 視覚的顕著度・見出し単調性・本文対比ジャンプ率 | `0.62` (`0.35`) | `0.98` (`1.00`) | Slop `FAIL(1)` / Clean `PASS(0)` |
| `05` **`density_balance`** | 2D 視覚重心偏り（中央寄せ漏れ）・過密／空白過多 | `0.38` (`0.15`) | `1.00` (`1.00`) | Slop `FAIL(1)` / Clean `PASS(0)` |
| `06` **`legibility_affordance`** | 背景 alpha 合成 WCAG コントラスト・行長・最小タップ領域 | `0.06` (`0.04`) | `0.98` (`1.00`) | Slop `FAIL(1)` / Clean `PASS(0)` |
| `07` **`responsive_stability`** | 3ビューポート横断の水平スクロール・要素脱落・順序逆転 | `0.10` (`0.12`) | `0.97` (`1.00`) | Slop `FAIL(1)` / Clean `PASS(0)` |

## ゼロプローズ規制コンポーネント合成（`trench catalog` / `trench compose`）

AI エージェントが生の HTML / CSS を直接記述する代わりに、**空間規制（WCAG AA `4.5:1` コントラスト・`4px` グリッド・CSS `subgrid` 横断軸整列・文字長に応じた自動カラム降格／折り返し昇格・最小タップ領域 `44px`）が組み込まれたコンポーネント定義**を UX タグで呼び出し、型付きスロット JSON のみを流し込むことで、最初から UI Slop が発生しない決定論的合成を提供します。

- **生コード注入の完全遮断（Zero-Prose Enforcement）**: `raw_html`・`css`・`style`・`script` 等の生コードフィールドは合成時に拒否され、全スロット文字列は厳格に HTML エスケープされます。
- **UX タグによる骨格アーキテクチャ切り替え**: 同一の JSON データに対して `--tag pop`（`bento-pop`）・`--tag seamless`（`seamless-fluid`）・`--tag editorial`（`editorial-ruled`）・`--tag dense-ops`（`dense-console`）・`--tag civic-jp`（`card-grid`）を切り替えるだけで、配色だけでなくコンポーネントの DOM / レイアウト骨格自体が変化し、全テーマが標準 3 ビューポート実測を合格します。
- **カスタム規制オーバーライド（`custom_pack`）**: 色・角丸・枠線・余白を JSON でカスタマイズ可能であり、合成前バリデータがコントラスト不足や `4px` グリッド逸脱、`44px` 未満の操作領域を即座に検出・拒否します。

### 同梱 MIT デザイナーズ・スタイルパック（全 10 種）

| パック ID | 骨格アーキテクチャ | 代表 UX タグ | 由来・参照 OSS デザインシステム（MIT License） |
| :--- | :--- | :--- | :--- |
| `dads-civic-jp` | `card-grid` | `civic-jp`, `accessible`, `gov` | `digital-go-jp/design-system-example-components-html` |
| `neobrutal-pop` | `bento-pop` | `pop`, `neobrutalism`, `bento` | `ekmas/neobrutalism-components` |
| `retroui-yellow` | `bento-pop` | `retro-pop`, `poster`, `sharp` | `Logging-Stuff/RetroUI` |
| `seamless-fluid` | `seamless-fluid` | `seamless`, `fluid`, `borderless` | `argyleink/open-props` |
| `basecoat-luma` | `card-grid` | `soft-rounded`, `shadcn`, `saas` | `hunvreus/basecoat` (`luma`) |
| `basecoat-sera` | `editorial-ruled` | `architectural`, `monochrome` | `hunvreus/basecoat` (`sera`) |
| `basecoat-mira` | `dense-console` | `dense-ops`, `compact`, `ops` | `hunvreus/basecoat` (`mira`) |
| `tufte-editorial` | `editorial-ruled` | `editorial`, `serif`, `academic` | `edwardtufte/tufte-css` |
| `webtui-gruvbox` | `dense-console` | `terminal-tui`, `dark`, `cli` | `webtui/webtui` (`@webtui/theme-gruvbox`) |
| `nes-8bit` | `bento-pop` | `retro-arcade`, `8bit`, `pixel` | `nostalgic-css/NES.css` |

## セットアップと使い方

実行環境に Chrome または Chromium がインストールされていれば、追加ランタイムなしで動作します。

### 1. インストール

**GitHub Releases（プリビルドバイナリ）**:
[Releases ページ](https://github.com/deshihito/Trench/releases) から OS / CPU に対応するアーカイブ（Linux x64/arm64, macOS arm64/x64, Windows x64）を取得し、`trench` と `trench-mcp` を `PATH` に配置します。

**Cargo（ソースからビルド・外部依存ゼロ）**:
```bash
cargo install --git https://github.com/deshihito/Trench.git trench-cli trench-mcp
```

### 2. CLI（ローカル検証・CI ゲート）

```bash
# URL またはローカル HTML ファイルを3ビューポート一括評価（コンパクト出力）
trench check http://localhost:3000

# JSON レポートを出力し、総合スコア 0.85 未満または error Fault 残存で終了コード 1 を返す
trench check ./dist/index.html --min-score 0.85 --grid 8 --json --out baseline.json

# CSS 修正後の改善量（Δv）と退行（has_regression）を検証
trench diff baseline.json http://localhost:3000

# UX タグで規制スタイルパックと 12 種のコンポーネントカタログを検索
trench catalog --tag pop

# 型付きスロット JSON から HTML を決定論的に合成し、同時に実ブラウザ 7 次元検証を実行
trench compose spec.json --tag editorial --out ./dist/index.html --verify
```

終了コードは `0`（合格 / 退行なし）、`1`（閾値未達 / `error` 残存 / 退行検出）、`2`（引数または実行時エラー）です。

### 3. MCP サーバー登録（Claude Code / Gemini CLI / Cursor）

`examples/mcp-configs/` に各クライアント用の設定例を同梱しています。

```json
{
  "mcpServers": {
    "trench": {
      "command": "trench-mcp",
      "args": []
    }
  }
}
```

MCP 経由では以下の 4 ツールが公開されます。
- **`trench_evaluate`**: `target`（URL または HTML パス）を計測し、セッション内 `snapshot_id` と 7 次元ベクトル・上位 `faults` を返却します。
- **`trench_diff`**: 修正後の `target` を直前のベースライン（または指定 `baseline_snapshot_id`）と比較し、次元別スコア増減・解消済み Fault・新規退行 Fault を返却します。
- **`trench_catalog`**: UX タグ（`pop`・`seamless`・`editorial`・`dense-ops` 等）で MIT スタイルパックと規制コンポーネントのスロット仕様を検索します。
- **`trench_compose`**: コンポーネント ID と型付きスロット JSON からゼロプローズ HTML を合成し、`verify: true` 指定時は実ブラウザ 7 次元検証と `snapshot_id` 記録までを一括実行します。

### 4. Agent Skill の導入

`skills/trench-layout/SKILL.md` をエージェントのスキルディレクトリへ配置することで、UI 実装完了前に `trench_evaluate` → Fault 処方箋に基づく CSS 修正 → `trench_diff` 退行確認のループが自動適用されます。

## 設定ファイル（`.trench.toml`）

プロジェクトルートに `.trench.toml` を配置するとデフォルト設定を上書きできます。

```toml
base_grid_px = 8.0
min_overall_score = 0.85
max_faults = 10
timeout_ms = 10000
```

## Security & License

セキュリティポリシーの詳細は [SECURITY.md](./SECURITY.md)、ライセンスは [MIT License](./LICENSE) を参照してください。
