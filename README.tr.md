<h1>
  <picture>
    <source media="(prefers-color-scheme: dark)" srcset="docs/assets/openrunner-logo-dark.svg">
    <img src="docs/assets/openrunner-logo-light.svg" alt="OpenRunner" height="56">
  </picture>
</h1>

[English](README.md) | [Dokümantasyon](https://openrunner.keremgok.tr/tr/) | [Sürümler](https://github.com/Open-Runner/OpenRunner/releases) | [Değişiklikler](CHANGELOG.md)

OpenRunner, GitHub Actions için Rust ile yazılmış açık kaynak bir self-hosted runner'dır. Gitea ve Forgejo job'larını da çalıştırır. Tek bir süreç birçok repository, organization ve enterprise'a hizmet verir. Üç kayıtla job beklerken [yaklaşık 10 MB bellek kullandı](#resmi-runner-ile-karşılaştırma).

[![OpenRunner'ın tanıtım filmi: resmi runner ile bellek karşılaştırması, GitHub'da seçilen repository'ler, birden fazla hesap ve sunucu, çalışan job'lar, başarısız bir job'ın ilk hatası, arama ve MCP ile bağlanan bir yapay zekâ istemcisi](docs/assets/openrunner-demo.webp)](https://openrunner.keremgok.tr/assets/openrunner-demo.mp4)

Filmi yüksek kalitede ve sesli izlemek için görüntüye tıklayın.

## Özellikler

- **Bütün kayıtlar için tek servis**: Yeni bir repository, organization veya enterprise eklemek için ikinci bir kurulum ya da yeniden başlatma gerekmez.
- **GitHub'da seçilen repository'ler**: [Sunucuyu](docs/github-app.tr.md) hesabınıza ve organization'larınıza bağlarsınız. GitHub'da seçtiğiniz her repository'nin kaydı, token gerekmeden kendiliğinden açılır.
- **Birden fazla sunucu, tek sayfa**: Linux, Windows ve macOS sunucularınızı [birinin web arayüzünden yönetirsiniz](docs/multiple-servers.tr.md).
- **Gitea ve Forgejo Actions**: GitHub'daki job'ların yanında [bir Gitea veya Forgejo sunucusunun job'larını da çalıştırırsınız](docs/gitea.tr.md).
- **Host ve container job'ları**: Düz job'lar doğrudan makinede çalışır ve Docker istemez. `container:`, `services:` veya Docker action kullanan job'lar Docker'da çalışır. İsterseniz sunucu veya kayıt için [tek bir mod seçebilir](docs/execution-modes.tr.md), yaygın derleme araçlarını içeren [hazır job image'larını](docs/job-images.tr.md) kullanabilirsiniz.
- **Web arayüzü ve MCP sunucusu**: Tarayıcıdan veya bir yapay zekâ istemcisinden [çalışan job'ları izler, başarısız job'ın ilk hatasını görür ve ayarları değiştirirsiniz](docs/web-interface.tr.md). İkisi de varsayılan olarak kapalıdır.
- **Kurum hesabıyla giriş**: Web arayüzü için bir OpenID Connect sağlayıcısıyla [SSO ayarlarsınız](docs/web-interface.tr.md#sso-ile-giriş). Kimlerin girebileceğini e-posta adresi veya domain ile seçersiniz. Sağlayıcıda yapılan çıkış, [buradaki oturumu da kapatabilir](docs/web-interface.tr.md#sso-ile-çıkış).
- **Fork koruması**: Repository'nin kendi branch'inden açılmayan pull request'lerin job'ları, örneğin fork'lardan gelenler, siz bir kayıt veya bütün sunucu için izin verene kadar [reddedilir](docs/security-and-hooks.tr.md#fork-pull-request-koruması).
- **Cache'ler ve sınırlar**: [Bağımlılık cache'lerini sunucuda tutabilir](docs/configuration.tr.md#dependency-cachelerini-sunucuda-tutma) ve [aynı anda çalışan job sayısını sınırlayabilirsiniz](docs/configuration.tr.md#sunucudaki-job-sayısını-sınırlama).
- **İmzalı güncellemeler**: `openrunner update` her sürümün imzasını denetler. Servis, çalışan job'lar bittikten sonra yeniden başlar.

## Desteklenen Platformlar

| Sistem  | Mimari                | Servis          | Docker job'ları |
|---------|-----------------------|-----------------|-----------------|
| Linux   | `x64`, `arm64`        | `systemd`       | Var             |
| macOS   | `arm64` Apple Silicon | `LaunchAgent`   | Var             |
| Windows | `x64`, `arm64`        | Windows servisi | Yok             |

## Hızlı Başlangıç

### 1. Kurulum

Sisteminize uygun dosyaları [Sürümler](https://github.com/Open-Runner/OpenRunner/releases) sayfasından indirin ve [imzalarını doğrulayın](docs/installation.tr.md#i̇ndirilen-dosyaları-doğrulama). Homebrew, sürümü kendisi indirir. Aşağıdaki komutların her biri servisi de başlatır.

**Debian ve Ubuntu**

```sh
sudo apt install ./openrunner_<sürüm>_amd64.deb
```

**RHEL, AlmaLinux ve Fedora**

```sh
sudo dnf install ./openrunner-<sürüm>-1.x86_64.rpm
```

**macOS**

```sh
brew install --cask KilimcininKorOglu/tap/openrunner
```

**Windows**, yönetici olarak açılmış PowerShell'de

```powershell
powershell -ExecutionPolicy Bypass -File .\install.ps1 -Binary .\openrunner-windows-x64.exe -Version <sürüm> -Apply
```

`arm64`, diğer Linux dağıtımları ve kurulum script'leri [Kurulum](docs/installation.tr.md) kılavuzunda anlatılır.

### 2. Kayıt

İki yoldan birini seçin. Linux'ta her komutun başına `sudo -u openrunner` yazın. Windows'ta önce yönetici olarak yeni bir PowerShell penceresi açın.

**Tek repository, token ile**

GitHub'da **Settings > Actions > Runners > New self-hosted runner** sayfasından bir kayıt token'ı kopyalayın. Ardından şu komutu çalıştırın:

```sh
openrunner configure --unattended --url https://github.com/<hesap>/<repo> --token <token> --registration <ad>
```

Çalışan servis kaydı birkaç saniye içinde alır.

**Birçok repository, GitHub'da seçerek**

```sh
openrunner app connect
```

Komutun yazdırdığı adresi açın, GitHub App'i onaylayın ve repository'leri seçin. Sunucu, şimdi ve sonradan seçtiğiniz her repository için bir kayıt açar. Organization için komuta `--organization <ad>` ekleyin. Sunucuda tarayıcı yoksa komutun yazdırdığı SSH tünelini kullanın. Ayrıntılar [GitHub App ile Kayıt](docs/github-app.tr.md) kılavuzundadır.

### 3. Workflow'da Kullanım

```yaml
jobs:
  build:
    runs-on: [self-hosted, openrunner]
```

Farklı sistemlerde sunucularınız varsa sistemi de yazın, örneğin `[self-hosted, Windows, X64]` veya `[self-hosted, macOS, ARM64]`.

## Kodlama Agent'ları için Plugin

Plugin, GitHub, Gitea veya Forgejo'daki bir repository'nin Actions job'larını OpenRunner sunucunuza taşıyan bir skill ekler. Plugin'i kurun, repository'yi agent'ınızda açın ve job'ları OpenRunner'a taşımasını isteyin. Skill'in attığı her adımı [kılavuz](docs/agent-skill.tr.md) anlatır.

| Agent              | Kurulum                                                                                                          | Güncelleme                                                                               |
|--------------------|------------------------------------------------------------------------------------------------------------------|------------------------------------------------------------------------------------------|
| Claude Code        | `/plugin install openrunner --marketplace Open-Runner/OpenRunner`                                                | Auto-update'i bir kez açtıktan sonra otomatik: `/plugin`, **Marketplaces**, `openrunner` |
| Codex              | `codex plugin marketplace add Open-Runner/OpenRunner`, ardından `codex plugin add openrunner@openrunner`         | Otomatik                                                                                 |
| OpenCode           | `opencode plugin add 'github:Open-Runner/OpenRunner#main::path:plugins/openrunner'`                              | Otomatik                                                                                 |
| GitHub Copilot CLI | `copilot plugin marketplace add Open-Runner/OpenRunner`, ardından `copilot plugin install openrunner@openrunner` | `copilot plugin update openrunner`                                                       |
| Devin CLI          | `devin plugins install 'Open-Runner/OpenRunner#plugins/openrunner'`                                              | `devin plugins update openrunner`                                                        |
| Antigravity        | `agy plugin install https://github.com/Open-Runner/OpenRunner/tree/main/plugins/openrunner`                      | Kurulum komutunu yeniden çalıştırın                                                      |

## Resmi Runner ile Karşılaştırma

Boştaki bellek kullanımı AlmaLinux `arm64` üzerinde, aynı üç repository ile ölçüldü. Tablo, resmi runner'ın ([`actions/runner`, `2c08e0f`](https://github.com/actions/runner/commit/2c08e0f25a4a47d58d3b7a04f70bb13cd84861e6)) en düşük sonucunu OpenRunner'ın en yüksek sonucuyla karşılaştırır:

| Runner       | Servis | Süreç | Thread | Bellek (`Pss`) |
|--------------|--------|-------|--------|----------------|
| Resmi runner | 3      | 6     | 65     | 272.278 kB     |
| OpenRunner   | 1      | 1     | 1      | 10.196 kB      |

Test repository'sindeki 13 workflow iki runner'da da aynı sonuçları, çıktıları, maskelenmiş secret'ları ve annotation'ları verdi. Yöntem ve bütün sonuçlar [Performans Karşılaştırmaları](docs/benchmarks.tr.md) sayfasındadır.

## Dokümantasyon

| Kılavuz                                                                 | Konu                                                            |
|-------------------------------------------------------------------------|-----------------------------------------------------------------|
| [Hızlı Başlangıç](docs/getting-started.tr.md)                           | İndirmeden ilk job'a kadar                                      |
| [Yapay Zekâ Agent'ları için Skill](docs/agent-skill.tr.md)              | Job'ları kodlama agent'ınızla sunucunuza taşıma                 |
| [Kurulum](docs/installation.tr.md)                                      | Paketler, Homebrew, kurulum script'leri ve kaynaktan derleme    |
| [Yapılandırma](docs/configuration.tr.md)                                | `config.toml`, ortam değişkenleri, sınırlar ve proxy            |
| [CLI Referansı](docs/cli.tr.md)                                         | Bütün komutlar ve seçenekler                                    |
| [GitHub App ile Kayıt](docs/github-app.tr.md)                           | Sunucuda token yazmadan, GitHub'da seçilen repository'ler       |
| [Birden Fazla Sunucu](docs/multiple-servers.tr.md)                      | Bütün sunucular tek web arayüzünde, hepsinde aynı repolar       |
| [Gitea ve Forgejo Actions](docs/gitea.tr.md)                            | Gitea ve Forgejo kayıtları, label'lar ve sertifikalar           |
| [Web Arayüzü ve MCP](docs/web-interface.tr.md)                          | Tarayıcıdan veya yapay zekâ istemcisinden yönetim ve SSO        |
| [Çalışma Modları](docs/execution-modes.tr.md)                           | Job'ın çalıştığı yer: makine veya Docker                        |
| [Job Image'ları](docs/job-images.tr.md)                                 | Container job'ları için derleme araçları içeren hazır image'lar |
| [Güvenlik ve Hook'lar](docs/security-and-hooks.tr.md)                   | Fork pull request'leri, izinler, secret maskeleme ve hook'lar   |
| [Gözlemlenebilirlik ve Bakım](docs/observability-and-maintenance.tr.md) | Prometheus metrikleri, cache'ler, temizlik ve tanılama log'ları |
| [Güncelleme ve Sorun Giderme](docs/updating-and-troubleshooting.tr.md)  | Güncelleme, yeniden başlatma ve sık görülen sorunların çözümü   |
| [Performans Karşılaştırmaları](docs/benchmarks.tr.md)                   | Resmi runner'ın yanında bellek ve workflow sonuçları            |
| [Runner Protokolü](docs/protocol.tr.md)                                 | GitHub ile runner arasındaki protokol                           |

## Geliştirme

Rust sürümü `rust-toolchain.toml` dosyasında sabittir. Kontroller ve release derlemeleri [Kaynaktan Derleme](docs/installation.tr.md#kaynaktan-derleme) bölümünde anlatılır. `Makefile` varsayılan olarak `cargo gc` kullanır; `CARGO=cargo` ile yalnızca Cargo kullanılır.

```sh
make build CARGO=cargo   # workspace'i derler
make check CARGO=cargo   # lint'leri ve bütün testleri çalıştırır
```

## Lisans

OpenRunner, tercihinize göre [Apache License 2.0](LICENSE-APACHE) veya [MIT](LICENSE-MIT) lisansıyla kullanılabilir. Her sürüm, içindeki üçüncü taraf kodun lisans metinlerini `THIRD_PARTY_LICENSES.txt` dosyasında verir.

Aksini açıkça belirtmediğiniz sürece, bu projeye eklenmek üzere gönderdiğiniz her katkı, Apache-2.0 lisansındaki tanıma göre, ek bir koşul olmadan yukarıdaki iki lisansla lisanslanır.