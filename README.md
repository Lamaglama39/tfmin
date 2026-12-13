# tfmin

Terraformとプロバイダー向けの`minimumReleaseAge`／`exclude-newer`です。
このツールは、Terraform RegistryとHashiCorp Releases APIから公開日を取得して以下を実行します。

- `tfmin lock`
  - `required_providers`の制約を満たし、かつ基準日時より前に公開された最新版を`.terraform.lock.hcl`に書き込みます
  - これにより、その後の`terraform init`は、`.terraform.lock.hcl`で指定したバージョンをインストールします。
- `tfmin check`
  - `.terraform.lock.hcl`のプロバイダーや、`.terraform-version`で固定したTerraformのバージョンが基準日時以降に公開されていると、終了コード1で失敗します
  - Terraformのバージョンが固定されていない場合も失敗します

## 動作環境

| 項目 | 内容 |
| --- | --- |
| OS | Linux（x86_64、aarch64）、macOS（x86_64、arm64）。Windowsでは確認していません |
| ネットワーク | `registry.terraform.io`と`api.releases.hashicorp.com`へのHTTPS（443番ポート）。プロキシは環境変数`HTTPS_PROXY`、`HTTP_PROXY`、`ALL_PROXY`、`NO_PROXY`で指定できます |
| Terraform | `tfmin`の実行には不要です（`tfmin`は`terraform`を実行しません）。ロックファイルの扱いはTerraform 1.16で確認しています |
| インストールスクリプト | `curl`、`tar`、`sha256sum`または`shasum` |
| ソースからビルドする場合 | Rust 1.88以降 |

Linux向けのバイナリは静的リンクなので、glibcのバージョンやディストリビューションに依存しません。
CA証明書はバイナリに組み込んであるので、OSにCA証明書が入っていないコンテナでも動きます。

## インストール

### インストールスクリプト（Linux、macOS）

GitHub Releasesからビルド済みのバイナリを取得し、`~/.local/bin`に置きます。
対応しているのは、Linux（x86_64、aarch64）とmacOS（x86_64、arm64）です。

```sh
curl --proto '=https' --tlsv1.2 -fsSL https://raw.githubusercontent.com/Lamaglama39/tfmin/main/install.sh | sh
```

次の環境変数で、バージョンとインストール先を変えられます。

| 環境変数 | 意味 | 既定値 |
| --- | --- | --- |
| `TFMIN_VERSION` | インストールするバージョン（`v0.1.1`など） | 最新版 |
| `TFMIN_INSTALL_DIR` | インストール先のディレクトリ | `~/.local/bin` |

```sh
curl --proto '=https' --tlsv1.2 -fsSL https://raw.githubusercontent.com/Lamaglama39/tfmin/main/install.sh | TFMIN_VERSION=v0.1.1 sh
```

### 手動でインストールする

GitHub Releasesから、プラットフォームに合う`tfmin-<ターゲット>.tar.gz`と、そのハッシュ値を書いた`.sha256`ファイルを取得します。
ハッシュ値を照合してから展開し、`PATH`の通ったディレクトリに置きます（インストールスクリプトも同じ照合をしています）。

```sh
target=aarch64-apple-darwin  # x86_64-apple-darwin、x86_64-unknown-linux-musl、aarch64-unknown-linux-musl
url=https://github.com/Lamaglama39/tfmin/releases/latest/download
curl --proto '=https' --tlsv1.2 -fsSLO "$url/tfmin-$target.tar.gz" -O "$url/tfmin-$target.tar.gz.sha256"
shasum -a 256 -c "tfmin-$target.tar.gz.sha256"  # Linuxではsha256sum -cでも可
tar -xzf "tfmin-$target.tar.gz"
mv tfmin ~/.local/bin/
```

`.tar.gz`には、バイナリの`tfmin`のほかに、`LICENSE`と、依存ライブラリのライセンス文をまとめた`THIRD_PARTY_LICENSES.txt`が入っています。

### Cargo

Rustの環境があれば、ソースからビルドしてインストールすることもできます。

```sh
cargo install --git https://github.com/Lamaglama39/tfmin --locked
```

`git clone`してからインストールする場合は、次のとおりです。

```sh
git clone https://github.com/Lamaglama39/tfmin.git
cd tfmin
cargo install --path . --locked
```

## アンインストール

インストールした方法に合わせて、バイナリを削除します。

```sh
# インストールスクリプトでインストールした場合
rm ~/.local/bin/tfmin   # TFMIN_INSTALL_DIRを指定した場合は、そのディレクトリ

# Cargoでインストールした場合
cargo uninstall tfmin
```

`tfmin`は、キャッシュなどのファイルを作りません。
不要であれば、設定ファイル（`~/.tfmin.toml`と、各プロジェクトの`.tfmin.toml`）も削除してください。
`tfmin lock`が書き込んだ`.terraform.lock.hcl`はTerraformのロックファイルなので、削除せずにそのまま使えます。

## 設定ファイル

`.tfmin.toml`を、Terraformのディレクトリかその親ディレクトリ（リポジトリのルートなど）に置きます。

```toml
min-release-age = "7d"        # s, m, h, d, w。単位なしは日数
exclude-newer = 2026-12-01    # 日付（UTC 0時）またはRFC 3339の日時
exclude = ["mycorp/internal"] # 対象外にするプロバイダー（registry.terraform.io以外のものは必須）。
                              # "terraform"を入れるとTerraform本体のチェックを外す
```

`minimumReleaseAge`／`exclude-newer` はどちらか一方でも、両方でも指定できます。
両方を指定した場合は、早い方の日時を基準にします。基準日時より前に公開されたリリースだけを許可します。

### グローバル設定

ホームディレクトリの`~/.tfmin.toml`は、すべてのプロジェクトに反映される設定です。
プロジェクトにも設定ファイルがある場合は、キーごとにプロジェクトの値を優先します。

優先順位は、高い順にCLI引数、プロジェクトの設定、グローバル設定です。

- プロジェクトの設定に書かれていないキーは、グローバル設定の値を使います。
- `exclude`はリストごと置き換わります。グローバル設定の`exclude`とは合わせません。
- `min-release-age`と`exclude-newer`は別のキーです
  - 例えば、グローバル設定に`min-release-age`、プロジェクトの設定に`exclude-newer`がある場合は、両方が反映され早い方の日時を基準にします
  - 基準を緩めたい場合は、プロジェクトの設定で同じキーを上書きしてください。
- `--config`を指定した場合は、そのファイルだけを読みます。グローバル設定は読みません。

読み込んだ設定ファイルは、実行時に`config:`の行に優先順位の高い順で表示します。

## 使い方

Terraformのディレクトリで実行します（または`--dir`で指定します）。

### モジュールを使わない場合

```sh
tfmin lock       # 条件を満たす基準日前の最新版をロックファイルに書き込む
terraform init   # ロックしたバージョンをインストールし、ハッシュを記録する
```

### モジュールを使う場合

ローカルのモジュール（`./modules/x`など）、Registryのモジュール、gitのモジュールのどれを使う場合も、`tfmin lock`の前に`terraform get`でモジュールを取得します。

```sh
terraform get    # モジュールだけを取得する（プロバイダーはインストールしない）
tfmin lock       # 子モジュールのrequired_providersも含めてロックファイルに書き込む
terraform init   # ロックしたバージョンをインストールし、ハッシュを記録する
```

`tfmin lock`は、`terraform get`が書く`.terraform/modules/modules.json`から子モジュールを探します。
`terraform get`をせずに`tfmin lock`を実行すると、子モジュールだけが使うプロバイダーがロックファイルに入らず、`terraform init`が基準日に関係なく最新版を入れてしまいます。

モジュールのバージョンは`.terraform.lock.hcl`で固定されず、このツールも確認しません。
そのためRegistryのモジュールは`version = "5.1.2"`のように完全に指定し、gitのモジュールは`?ref=<コミットのSHA>`で指定することを推奨します。

### 共通事項

- `tfmin lock`は、許可されるロック済みのバージョンを維持し、足りないものを追加し、新しすぎるものを置き換えます。
  - 維持するエントリーは、ハッシュを含めて1文字も変えません。
  - 変えたエントリーは`version`だけになり、ハッシュは消えます（ハッシュはバージョンごとの値のため）。
  - バージョンを下げたときは、`downgrade`と理由（基準日以降の公開、制約外、Registryにない）を表示し、警告を出します。

    ```text
    downgrade registry.terraform.io/hashicorp/aws 6.75.0 -> 6.74.0 (6.75.0 was published after the cutoff, at 2026-12-03T20:04:31Z)
    ```

  - エントリーが変わったら、手元で`terraform init`を実行してハッシュを記録してから、ロックファイルをコミットしてください（CIでも使う場合は[CIでの確認](#ciでの確認)を参照）。
- プロバイダーを更新するときは、`terraform init -upgrade`の代わりに`tfmin lock --upgrade`を使います。
  - `.tf`ファイルの`required_providers`の制約を満たし、かつ基準日時より前に公開されたバージョンのうち、最新のものに上げます。
  - 例えば`hashicorp/aws`の制約が`~> 6.0`で基準日が12/1の場合、11/23公開の6.74.0までは上げますが、12/3公開の6.75.0は選びません（日付はUTC）。
- 手元と別のプラットフォームでも使う場合（CIなど）は、`terraform init`の後に`terraform providers lock -platform=linux_amd64 -platform=darwin_arm64`のように実行し、使うすべてのプラットフォームのハッシュを記録します（[CIでの確認](#ciでの確認)を参照）。

### CIでの確認

CIでは、Terraformをインストールする前に`tfmin check`を実行します。
新しすぎるプロバイダーやTerraformが見つかった場合は、ここで止まります。

```sh
tfmin check                        # Terraformをインストールする前に実行する
# .terraform-versionのバージョンをインストールする（hashicorp/setup-terraformなど）
terraform init -lockfile=readonly  # ロックファイルを書き換えさせない
```

GitHub Actionsでは次のように書きます。

```yaml
name: terraform
on: pull_request
permissions:
  contents: read
jobs:
  terraform:
    runs-on: ubuntu-24.04
    steps:
      - uses: actions/checkout@3d3c42e5aac5ba805825da76410c181273ba90b1 # v7.0.1
        with:
          persist-credentials: false
      - name: Install tfmin
        env:
          ASSET: tfmin-x86_64-unknown-linux-musl.tar.gz
          SHA256: 3743e9be526c655a194b4b7ef6ccf41eb15394888d81f9197535c8c6a89dd73d
        run: |
          curl --proto '=https' --tlsv1.2 -fsSLO "https://github.com/Lamaglama39/tfmin/releases/download/v0.1.0/$ASSET"
          echo "$SHA256  $ASSET" | sha256sum -c -
          mkdir -p "$HOME/.local/bin"
          tar -xzf "$ASSET" -C "$HOME/.local/bin" tfmin
          echo "$HOME/.local/bin" >> "$GITHUB_PATH"
      - run: tfmin check # Terraformをインストールする前に実行する
      - id: tf
        run: echo "version=$(cat .terraform-version)" >> "$GITHUB_OUTPUT"
      - uses: hashicorp/setup-terraform@dfe3c3f87815947d99a8997f908cb6525fc44e9e # v4.0.1
        with:
          terraform_version: ${{ steps.tf.outputs.version }}
      - run: terraform init -lockfile=readonly # ロックファイルを書き換えさせない
```

- アクションは、タグ（`@v4`など）ではなくコミットのSHAで固定してください。タグは後から別のコミットに付け替えられるためです。
- `tfmin`も、バージョンだけでなく、ファイルのSHA-256を書いて固定します。リリースのファイルは後から差し替えられるためです。
  - `SHA256`は、そのリリースの`.sha256`ファイルに書かれている値です。`tfmin`を更新するときは、URLのバージョンと`SHA256`を書き換えます。
  - arm64のランナー（`ubuntu-24.04-arm`）では、`ASSET`を`tfmin-aarch64-unknown-linux-musl.tar.gz`に、`SHA256`をそのファイルの値に変えてください。

`tfmin lock`でエントリーが変わったときは、手元で`terraform init`を実行した後、`terraform providers lock`でCIのプラットフォームのハッシュも記録してから、ロックファイルをコミットしてください。

```sh
terraform init
terraform providers lock -platform=linux_amd64 -platform=darwin_arm64  # CIと手元のプラットフォームを並べる
```

- 手元の`terraform init`だけでは、ハッシュ（`h1:`）は手元のプラットフォームの分しか記録されません。
  - CIの`terraform init -lockfile=readonly`は、プロバイダーを照合してインストールしますが、CIのプラットフォームのハッシュを書き込めないので、`Provider lock file not updated`という警告を出します。
- `version`だけのエントリーのままコミットした場合も、同じ警告を出すだけで失敗せず、ハッシュを照合しないままプロバイダーをインストールします。
- CIのプラットフォームのハッシュまで記録しておけば、この警告は出ません。警告が出たら、ハッシュの記録漏れを疑ってください。

### オプション

オプションは`tfmin check`と`tfmin lock`で共通です（`--upgrade`を除く）。`tfmin --help`でも確認できます。

| オプション | 意味 |
| --- | --- |
| `--dir <DIR>` | Terraformのルートモジュールのディレクトリ（既定値はカレントディレクトリ） |
| `--config <FILE>` | 設定ファイルを指定します。指定したファイルだけを読み、グローバル設定は読みません |
| `--min-release-age <AGE>` | 設定ファイルの`min-release-age`を上書きします（例：`7d`） |
| `--exclude-newer <DATE>` | 設定ファイルの`exclude-newer`を上書きします（例：`2026-12-01`） |
| `--upgrade` | `tfmin lock`だけで使えます。許可されているロック済みのバージョンも選び直します |

### 終了コード

| コード | 意味 |
| --- | --- |
| `0` | 問題なし |
| `1` | Terraformかプロバイダーが新しすぎる、またはTerraformのバージョンが固定されていない（`tfmin check`のみ） |
| `2` | エラー |

## Terraform本体

ロックファイルではTerraform本体を固定できません。
そこで`tfmin check`は、`.terraform-version`で固定したバージョンを読み、その公開日を調べます。`.terraform-version`は、tfenvと同じく`--dir`とその親ディレクトリから探します。

`tfmin`は`terraform`を実行しません。改ざんされたバイナリなら、バージョンを聞くために実行した時点で被害が出るためです。また、リリース版のビルド情報からはバージョンを読めません。

`tfmin check`は次の場合に失敗し、`required_version`を満たす許可された最新のリリースを表示します。

- 固定したバージョンが新しすぎる
- ファイルに正確なバージョンが書かれていない（`latest`、`min-required`など）
- ファイルがない

`.terraform-version`は、tfenvとtfswitchが読みます。miseの場合は`mise settings add idiomatic_version_file_enable_tools terraform`を実行してください。
GitHub Actionsでは、[CIでの確認](#ciでの確認)の例のように、`.terraform-version`の値をhashicorp/setup-terraformに渡します。

Terraformのバージョンを別の方法で固定している場合は、`exclude`に`"terraform"`を追加してください。

## 仕組み

`tfmin lock`は、変更するエントリーを`version`属性だけにして書き出します。変更しないエントリーはそのまま残します。
その後の`terraform init`と`terraform providers lock`は、そのバージョンを使い、`constraints`と`hashes`を補います。

`tfmin lock`は、`--dir`と、`.terraform/modules/modules.json`に載っているすべてのモジュールの`*.tf`ファイルにある`required_providers`から制約を読みます。

## 制約事項

- 対象は`registry.terraform.io`のプロバイダーだけです。それ以外は`exclude`に入れる必要があります。
- 設定ファイルは親ディレクトリもたどって探します。他のユーザーが書き込める場所（`/tmp`など）の下では実行しないでください。置かれた設定ファイルで`exclude`などを変えられてしまいます。
- Terraform本体は`.terraform-version`でだけ確認します。また、`tfmin lock`はTerraform本体のバージョンを変更しません。
- `tfmin lock`は、`*.tf.json`ファイルと、`required_providers`に書かれていないプロバイダーを読みません。ただし、ロックファイルに記載があれば`tfmin check`で検出できます。
- CA証明書は、バイナリに組み込んだもの（Mozillaのルート証明書）だけを使い、OSの証明書ストアは使いません。そのため、独自のルート証明書でTLSを中継するプロキシ（社内のSSLインスペクションなど）の下では接続できません。

## 開発

- テストの実行方法と、テストで確認している内容は[TESTING.md](TESTING.md)にまとめています。
- `v`で始まるタグ（`v0.2.0`など）をpushすると、GitHub Actionsがビルドし、GitHub Releasesに公開します。
  - 公開するファイルは、各プラットフォームの`tfmin-<ターゲット>.tar.gz`と、そのハッシュ値を書いた`.sha256`です。
  - `.tar.gz`に入れる`THIRD_PARTY_LICENSES.txt`は、`scripts/third-party-licenses.py`が、そのプラットフォームのバイナリに入る依存ライブラリのライセンス文をまとめて作ります。
  - タグを付ける前に、`Cargo.toml`の`version`をタグに合わせてください（`tfmin --version`に表示されます）。

## ライセンス

[MIT License](LICENSE)

配布する`.tar.gz`には、依存ライブラリのライセンス文を`THIRD_PARTY_LICENSES.txt`として同梱しています。
