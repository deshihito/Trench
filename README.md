# Trench

**Trench** は、コーディングエージェント（AI）が UI/UX を実装する際に「視覚を持たないこと」に起因して発生する配置不良（UI Slop）を、**決定論的なテキストベースの評価ベクトルと空間差分診断（Spatial Faults）**へ変換することで根本解決する評価エンジン・CLI・MCPサーバー・Agent Skill です。

## 背景と解決アプローチ

既存のブラウザ操作系ツールやプロンプト指示には以下の限界があります。

- **Accessibility Tree ベース**: 要素の意味構造は取得できるが、実座標・余白・重なり・はみ出しといった空間幾何情報が欠落する。
- **スクリーンショット + VLM ベース**: トークン消費とレイテンシが大きい割に、数ピクセルの軸ズレや余白リズムの不整合といった定量的な配置不良の検出精度が安定しない。
- **事前プロンプト型の UI Skill**: 「8ptグリッドを守る」といった事前指示にとどまり、描画結果を検証する決定論的なフィードバックループを持たない。

Trench は Headless Chromium の Chrome DevTools Protocol（`DOMSnapshot.captureSnapshot`）から全ノードの計算済みスタイル・実座標（Bounding Box）・ペイント順を一括取得し、7次元の正規化スコアベクトル（`0.00`–`1.00`）および修正直結型の空間違反リストへと圧縮してエージェントへ返却します。

## アーキテクチャ構成

1. **`trench-core`（Rust コアエンジン）**
   - CDP `DOMSnapshot` によるマルチビューポート（Desktop `1280x800` / Tablet `768x1024` / Mobile `390x844`）空間スナップショット取得
   - 安定CSSセレクタ逆引き生成と R-tree 空間インデックス構築
   - 7次元評価ベクトル（Trench Vector v1）および Spatial Faults 算出
2. **`trench-cli`（CLI / CI ゲート）**
   - `trench check <url|html>` によるローカル計測および CI 品質ゲート（`--min-score`、終了コード制御）
   - `trench diff <before> <after>` による修正前後のベクトル差分検証
3. **`trench-mcp`（stdio MCP サーバー）**
   - `trench_evaluate` / `trench_diff` ツールを最小トークンの構造化出力で公開
4. **`skills/trench-layout`（Agent Skill）**
   - エージェントに「UI実装 → `trench_evaluate` 計測 → `faults` に基づくCSS修正 → `trench_diff` での退行ゼロ確認」の自律ループを実行させるワークフロー定義

## Trench Vector v1（7次元評価ベクトル）

| 次元キー | 評価対象 | 主な検出対象（Spatial Faults） |
| :--- | :--- | :--- |
| `collision_free` | 非干渉・非切断 | 意図しない要素同士の矩形重なり、親コンテナからの `overflow` はみ出し・文字切れ |
| `alignment` | 軸整列度 | 近傍・兄弟要素間の左端・中央・右端・ベースラインの微小な軸ズレ（1〜8px Slop） |
| `rhythm_consistency` | 余白・グリッド一貫性 | 基準グリッド（4px/8px）からの逸脱、対称パディングや兄弟要素間ギャップの不均一 |
| `visual_hierarchy` | 視覚的階層性 | 見出し→本文→補助要素におけるサイズ・ウェイト・輝度差の逆転やジャンプ率不足 |
| `density_balance` | 密度・重心バランス | ビューポート・セクション内の視覚的重心の偏り、極端な過密領域や不自然な空白 |
| `legibility_affordance` | 可読性・操作領域 | 実効背景色とのWCAGコントラスト比不足、過長な行幅、最小クリック領域（44x44px）不足 |
| `responsive_stability` | レスポンシブ安定性 | 3ビューポート横断での水平スクロール発生、モバイル幅での要素脱落・視覚順序破綻 |

## パッケージ名前空間

- コマンド / バイナリ名: `trench`
- 配布パッケージ名（予定）: `trench-ui` / `trench-mcp`（crates.io・npm）

## License

[MIT License](./LICENSE)
