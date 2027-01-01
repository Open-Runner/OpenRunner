# Gitea ve Forgejo Actions

OpenRunner, Gitea ve Forgejo sunucularının job'larını da çalıştırır. Tek servis aynı anda GitHub'daki ve bu sunuculardan bir veya daha fazlasındaki kayıtlara hizmet verebilir.

Actions özelliği açık olan Gitea 1.27.0 ve sonraki sürümler ile Forgejo 15 ve sonraki sürümler desteklenir.

## Kayıt Ekleme

Kaydın kimin job'larını alacağını `--url` adresi belirler:

| Kimin job'ları   | Sunucudaki runner ayarları                    | `--url`                              |
|------------------|-----------------------------------------------|--------------------------------------|
| Bir repository   | Repository **Settings > Actions > Runners**   | `https://git.example.com/OWNER/REPO` |
| Bir organizasyon | Organizasyon **Settings > Actions > Runners** | `https://git.example.com/ORG`        |
| Tüm sunucu       | **Site Administration > Actions > Runners**   | `https://git.example.com`            |

Arayüz Türkçeyse **Actions** menüsünün adı **İşlemler**, **Runners** menüsünün adı **Çalıştırıcılar**'dır.

Çalışan servis yeni kaydı birkaç saniye içinde alır. macOS ve Windows'ta aşağıdaki komutları [CLI Referansı](cli.tr.md#coklu-kayt-kullanm) sayfasındaki gibi başlatın.

### Gitea'da

1. Sunucuda runner ayarlarını açın ve **Yeni çalıştırıcı oluştur** (**Create new Runner**) düğmesinden kayıt token'ını kopyalayın.
2. OpenRunner'ın çalıştığı makinede kaydı ekleyin:

    ```sh
    sudo -u openrunner openrunner configure --unattended --server-type gitea \
      --url https://git.example.com/OWNER/REPO --token <token> --registration <ad>
    ```

### Forgejo'da

1. Sunucuda runner ayarlarını açın ve **Yeni çalıştırıcı oluştur** (**Create new runner**) düğmesiyle bir runner oluşturun. Açılan sayfa runner'ın UUID'sini ve token'ını gösterir.
2. OpenRunner'ın çalıştığı makinede kaydı ekleyin:

    ```sh
    sudo -u openrunner openrunner configure --unattended --server-type forgejo \
      --url https://git.example.com/OWNER/REPO --uuid <uuid> --token <token>
    ```

Runner, Forgejo'da verdiğiniz adı korur. OpenRunner bu token'ı kaydeder, çünkü kayıt onunla çalışır. Forgejo'nun kayıt token'ları desteklenmez, çünkü Forgejo onları "deprecated" olarak işaretlemiştir.

### Erişim Token'ı ile

`--token` yerine `--pat` ile sunucunun bir erişim token'ını verebilirsiniz. Bu durumda runner'ı OpenRunner oluşturur, adını `--name` belirler. Erişim token'ı, repository için `write:repository`, organizasyon için `write:organization`, tüm sunucu için `write:admin` yetkisini ister. OpenRunner bu token'ı kaydetmez.

Forgejo'da `--ephemeral` için `--pat` veya tek iş için oluşturduğunuz bir runner gerekir.

### Web Arayüzünde

Kaydı [web arayüzünün](web-interface.tr.md) **Kayıtlar** sayfasından veya `add_registration` MCP aracıyla da ekleyebilirsiniz. Bu iki yol yalnızca `https` kullanan ve sertifikasına sistemin güvendiği sunuculara ulaşır.

## Label'lar

Label, sunucuya kaydın hangi job'ları alacağını, OpenRunner'a da bu job'ların nerede çalışacağını söyler:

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

OpenRunner bir Gitea veya Forgejo sunucusuna yalnızca `https` ile ve sistemin güvendiği bir sertifikayla bağlanır. `configure` komutunun iki seçeneği bunu tek bir kayıt için değiştirir:

- **`--ca-file <yol>`** sertifika otoritenizin sertifikalarını içeren bir PEM dosyası alır. OpenRunner dosyanın içeriğini saklar, bu yüzden dosyayı silebilirsiniz. JavaScript action'ları ve action indiren `git` de bu otoriteye güvenir. `run:` adımının başlattığı `curl` gibi programlar güvenmez.
- **`--allow-http`** `http` ile başlayan adrese izin verir. Bu durumda token'lar, job'ların secret'ları ve log'lar yolda şifrelenmez. Bu seçeneği yalnızca güvendiğiniz bir ağda kullanın.

Bu değerleri sonradan değiştirmek için kaydı `--replace` ile yeniden ekleyin.

Sunucu bir isteği başka bir adrese yönlendirirse OpenRunner yönlendirmeyi izlemez ve yeni adresi gösterir. Kaydı o adresle ekleyin.

## Action'lar

`uses: owner/repo@ref`, action'ı sunucunun bildirdiği adresten indirir. Yönetici değiştirmediyse bu adres Gitea'da `github.com`, Forgejo'da `data.forgejo.org` olur. `uses: https://git.example.com/owner/repo@v1` gibi tam adresler de çalışır. OpenRunner, job'ın token'ını yalnızca job'ın geldiği sunucuya gönderir. Bu yüzden başka bir sunucudaki action'lar herkese açık olmalıdır.

OpenRunner bunun için `git` istemez. Makinedeki `git` programını yalnızca sunucu arşiv vermiyorsa veya adres `ssh://` ile başlıyorsa kullanır. Go ile yazılmış action'lar için makinede veya image'da Go bulunmalıdır.

`actions/checkout` workflow değişmeden çalışır. Artifact action'ları sunucuya göre değişir:

| Sunucu  | Çalışan artifact action'ları                                                                                              |
|---------|---------------------------------------------------------------------------------------------------------------------------|
| Gitea   | `actions/upload-artifact` ve `actions/download-artifact`                                                                  |
| Forgejo | `forgejo/upload-artifact@v4` ve `forgejo/download-artifact@v4`; `actions/upload-artifact` için yalnızca 4. ve 5. sürümler |

## Cache'ler

Gitea ve Forgejo, `actions/cache` ve benzeri action'ların cache'leri için bir depo sunmaz. Bu yüzden bu sunuculardaki kayıtlar, siz `cache_server = false` yazmadıkça [yerel cache sunucusunu](configuration.tr.md#dependency-cachelerini-sunucuda-tutma) kullanır. Değer `false` ise bu action'lar yalnızca bir uyarı yazar.

## Forgejo'daki Workflow'lar

- **Context'ler**: `github` context'i `forgejo` ve `forge` adlarıyla da kullanılabilir.
- **Token**: Her `run:` adımı, job'ın token'ını `FORGEJO_TOKEN` ve `GITHUB_TOKEN` değişkenlerinde bulur. Workflow bu değişkenlere başka bir değer verebilir. GitHub ve Gitea'da adım token'ı yalnızca workflow isterse alır.
- **Özetler**: Forgejo 15, adımların `GITHUB_STEP_SUMMARY` dosyasına yazdığı metni saklamaz.

## Kaydı Silme ve Değiştirme

```sh
sudo -u openrunner openrunner remove --pat <erişim token'ı> --registration <ad>
```

Gitea ve Forgejo bir runner'ı yalnızca erişim token'ı ile siler, bu yüzden `--token` burada çalışmaz. Erişim token'ı yukarıdaki yetkinin aynısını ister. `--local` ile OpenRunner yalnızca kendi dosyalarını siler. Ardından runner'ı sunucunun ayarlarından silin.

İki sunucu da bir runner'ın yerine yenisini koymaz. `configure --replace` yeni bir runner ekler, `--pat` verildiyse ardından eskisini siler. `--pat` verilmediyse eski runner sunucuda kalır ve komut onun adını yazar.

## GitHub'dan Farklar

- **Paralel job'lar**: Bir kayıt, GitHub'da olduğu gibi aynı anda tek job çalıştırır. Daha fazla paralel job için kayıt ekleyin. [`max_concurrent_jobs`](configuration.tr.md#sunucudaki-job-saysn-snrlama) bütün sunucuların job'larını birlikte sayar.
- **Bulunmayanlar**: `--jitconfig` ve [GitHub App](github-app.tr.md) yalnızca GitHub ile çalışır. `--runnergroup`, `--work` ve `--disableupdate` seçeneklerinin etkisi yoktur.
- **Kubernetes**: `kubernetes://` içeren label'lar reddedilir.
- **Fork'lardan gelen pull request'ler**: [`fork_pull_requests`](security-and-hooks.tr.md#fork-pull-request-korumas) açık değilse bunların ve `refs/for/<branch>` adresine gönderilen pull request'lerin job'ları Gitea ve Forgejo'da da reddedilir.
