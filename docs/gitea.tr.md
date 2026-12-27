# Gitea Actions

OpenRunner bir Gitea sunucusunun job'larını da çalıştırır. Tek servis aynı anda GitHub'daki ve bir veya daha fazla Gitea sunucusundaki kayıtlara hizmet verebilir.

Actions özelliği açık olan Gitea 1.27.0 ve sonraki sürümler desteklenir.

## Kayıt Ekleme

1. Gitea sunucusunda runner ayarlarını açın ve **Yeni çalıştırıcı oluştur** (**Create new Runner**) düğmesinden kayıt token'ını kopyalayın. Türkçe Gitea'da **Actions** menüsünün adı **İşlemler**, **Runners** menüsünün adı **Çalıştırıcılar**'dır:

    | Kimin job'ları   | Token'ın yeri                                 | `--url`                              |
    |------------------|-----------------------------------------------|--------------------------------------|
    | Bir repository   | Repository **Settings > Actions > Runners**   | `https://git.example.com/OWNER/REPO` |
    | Bir organizasyon | Organizasyon **Settings > Actions > Runners** | `https://git.example.com/ORG`        |
    | Tüm sunucu       | **Site Administration > Actions > Runners**   | `https://git.example.com`            |

2. OpenRunner'ın çalıştığı makinede kaydı ekleyin:

    ```sh
    sudo -u openrunner openrunner configure --unattended --server-type gitea \
      --url https://git.example.com/OWNER/REPO --token <token> --registration <ad>
    ```

Çalışan servis kaydı birkaç saniye içinde alır. macOS ve Windows'ta komutu [CLI Referansı](cli.tr.md#coklu-kayt-kullanm) sayfasındaki gibi başlatın.

`--token` yerine `--pat` ile bir Gitea erişim token'ı verebilirsiniz. OpenRunner bu durumda kayıt token'ını sunucudan kendisi ister. Erişim token'ı, repository için `write:repository`, organizasyon için `write:organization`, tüm sunucu için `write:admin` yetkisini ister. OpenRunner bu token'ı kaydetmez.

Kaydı [web arayüzünün](web-interface.tr.md) **Kayıtlar** sayfasından veya `add_registration` MCP aracıyla da ekleyebilirsiniz. Bu iki yol yalnızca `https` kullanan ve sertifikasına sistemin güvendiği sunuculara ulaşır.

## Label'lar

Label, Gitea'ya kaydın hangi job'ları alacağını, OpenRunner'a da bu job'ların nerede çalışacağını söyler:

| Label                           | Workflow'daki `runs-on` | Job'ın çalıştığı yer    |
|---------------------------------|-------------------------|-------------------------|
| `linux:host` veya `linux`       | `linux`                 | Makinenin kendisi       |
| `ubuntu:docker://debian:stable` | `ubuntu`                | Bu image'ın container'ı |

`--labels` verilmezse kayıt `ubuntu-latest`, `ubuntu-26.04`, `ubuntu-24.04` ve `ubuntu-22.04` label'larını alır. Bu label'ların job'ları, kayıt eklenirken geçerli olan [`default_image`](configuration.tr.md#genel-ayarlar) container'ında çalışır. Dördü de aynı image'ı kullanır, yani label'ın adı Ubuntu sürümünü seçmez. Image'ı sonradan değiştirmek için kaydı `--replace` ile yeniden ekleyin. macOS ve Windows'ta `--labels macos:host` gibi bir değer verin.

`--labels` varsayılan label'ların yerine geçer. `self-hosted` ve `openrunner` label'ları kendiliğinden eklenmez.

Kaydın [`execution_mode`](execution-modes.tr.md) değeri label'lar için bir sınırdır:

- **`auto`**: Label karar verir.
- **`host`**: Label'ı bir image gösteren job hatayla biter.
- **`container`**: Label'ı makineyi gösteren job hatayla biter. Kendi `container:` değeri olan job çalışır.

## `http` veya Özel Sertifika Otoritesi Kullanan Sunucular

OpenRunner bir Gitea sunucusuna yalnızca `https` ile ve sistemin güvendiği bir sertifikayla bağlanır. `configure` komutunun iki seçeneği bunu tek bir kayıt için değiştirir:

- **`--ca-file <yol>`** sertifika otoritenizin sertifikalarını içeren bir PEM dosyası alır. OpenRunner dosyanın içeriğini saklar, bu yüzden dosyayı silebilirsiniz. JavaScript action'ları ve action indiren `git` de bu otoriteye güvenir. `run:` adımının başlattığı `curl` gibi programlar güvenmez.
- **`--allow-http`** `http` ile başlayan adrese izin verir. Bu durumda token'lar, job'ların secret'ları ve log'lar yolda şifrelenmez. Bu seçeneği yalnızca güvendiğiniz bir ağda kullanın.

Bu değerleri sonradan değiştirmek için kaydı `--replace` ile yeniden ekleyin.

Sunucu bir isteği başka bir adrese yönlendirirse OpenRunner yönlendirmeyi izlemez ve yeni adresi gösterir. Kaydı o adresle ekleyin.

## Action'lar

`uses: owner/repo@ref`, action'ı Gitea sunucusunun bildirdiği adresten indirir. Yönetici değiştirmediyse bu adres `github.com` olur. `uses: https://git.example.com/owner/repo@v1` gibi tam adresler de çalışır.

OpenRunner bunun için `git` istemez. Makinedeki `git` programını yalnızca sunucu arşiv vermiyorsa veya adres `ssh://` ile başlıyorsa kullanır. Go ile yazılmış action'lar için makinede veya image'da Go bulunmalıdır.

`actions/checkout`, `actions/upload-artifact` ve `actions/download-artifact` workflow değişmeden çalışır.

## Cache'ler

Gitea, `actions/cache` ve benzeri action'ların cache'leri için bir depo sunmaz. Bu yüzden Gitea kayıtları, siz `cache_server = false` yazmadıkça [yerel cache sunucusunu](configuration.tr.md#dependency-cachelerini-sunucuda-tutma) kullanır. Değer `false` ise bu action'lar yalnızca bir uyarı yazar.

## Kaydı Silme ve Değiştirme

```sh
sudo -u openrunner openrunner remove --pat <erişim token'ı> --registration <ad>
```

Gitea bir runner'ı yalnızca erişim token'ı ile siler, bu yüzden `--token` burada çalışmaz. Erişim token'ı yukarıdaki yetkinin aynısını ister. `--local` ile OpenRunner yalnızca kendi dosyalarını siler. Ardından runner'ı Gitea sunucusunun ayarlarından silin.

Gitea bir runner'ın yerine yenisini koymaz. `configure --replace` yeni bir runner ekler, `--pat` verildiyse ardından eskisini siler. `--pat` verilmediyse eski runner sunucuda kalır ve komut onun adını yazar.

## GitHub'dan Farklar

- **Paralel job'lar**: Bir kayıt, GitHub'da olduğu gibi aynı anda tek job çalıştırır. Daha fazla paralel job için kayıt ekleyin. [`max_concurrent_jobs`](configuration.tr.md#sunucudaki-job-saysn-snrlama) iki sunucunun job'larını birlikte sayar.
- **Bulunmayanlar**: `--jitconfig` ve [GitHub App](github-app.tr.md) yalnızca GitHub ile çalışır. `--runnergroup`, `--work` ve `--disableupdate` seçeneklerinin etkisi yoktur.
- **Kubernetes**: `kubernetes://` içeren label'lar reddedilir.
- **Fork'lardan gelen pull request'ler**: [`fork_pull_requests_disabled`](security-and-hooks.tr.md) Gitea kayıtlarında da çalışır.
