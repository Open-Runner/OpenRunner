# Güvenlik ve Hook'lar

OpenRunner; katı dosya izinleri, TLS doğrulaması, secret maskeleme, fork pull request engelleme ve job yaşam döngüsü hook'ları sunar.

## Fork Pull Request Koruması

Fork'tan herkes pull request açabilir ve bu pull request'in job'ları o kişinin kodunu çalıştırır. Bu yüzden OpenRunner bu job'ları, hiçbir ayar gerekmeden, bütün kayıtlarda reddeder.

Yalnızca repository'nin kendi branch'inden açılan pull request'ler çalışır, çünkü bunları açan kişi repository'ye zaten yazabilir. Diğerlerinin hepsi aynı şekilde reddedilir:

- Bir fork'tan veya asıl repository'den sizin fork'unuza açılan pull request'ler
- Kaynak repository'si silinmiş pull request'ler
- Gitea ve Forgejo'da fork olmadan `refs/for/<branch>` adresine gönderilen pull request'ler. Bunun için repository'yi okuyabilmek yeterlidir

Gitea ve Forgejo'da branch'i silinmiş bir pull request, fork'suz gönderilenle aynı görünür. Bu yüzden branch silindikten sonra başlayan job'ları da reddedilir. Birleştirmenin job'ları yine çalışır.

Bunları tek bir kayıtta çalıştırmak için o kayıtta `fork_pull_requests` ayarını açın. Web arayüzünde **Kayıtlar** sayfasından kaydı açın; ayar kaydın sayfasındadır:

```toml
[registrations.repo-a]
fork_pull_requests = true
```

Ayarı kayıt bölümlerinin üstüne yazarsanız veya `OPENRUNNER_FORK_PULL_REQUESTS=true` kullanırsanız bütün kayıtlarda geçerli olur. `fork_pull_requests = false` yazan bir kayıt bu durumda da bu job'ları reddeder.

Eski `fork_pull_requests_disabled = ["repo-a"]` listesinin anlamı değişmedi: listedeki kayıt, kendi değeri yoksa bu job'ları reddeder. Artık bu listeye ihtiyacınız yok.

Reddedilen job, hiçbir adım çalışmadan `Set up job` içinde şu hatayla durur:

```text
Fork pull request jobs are disabled for this registration.
```

`keep_workspace = true` ayarında host job'ları dosyalarını sonraki job'a bırakır. Fork'lardan gelen pull request job'ları bunun dışındadır: boş bir çalışma klasörüyle başlar ve klasörü boş bırakır. Herkese açık repository'lerde `keep_workspace_fork_pull_requests` ayarını kapalı tutun. Bu ayar açıkken fork'un kodu, sonraki job'ın çalıştıracağı dosyalar bırakabilir ([Host Job'larının Çalışma Klasörü](execution-modes.tr.md#host-joblarnn-calsma-klasoru) bölümüne bakın).

## Kimlik Bilgisi Saklama ve Dosya İzinleri

- Tüm kayıt dosyaları (`.runner`, `.credentials`, `.credentials_rsaparams`, `.service`, session key'leri) ve installer tarafından oluşturulan `config.toml` dosyaları geçici dosya üzerinden atomik olarak `0600` izniyle yazılır.
- RSA kayıt anahtarları yalnızca ilgili `<data_dir>/registrations/<ad>` dizini içinde `0600` izniyle tutulur.
- `deploy/install.sh` veri ve config dizinlerini `0750` izniyle (`openrunner:openrunner`) oluşturur.
- Windows'ta dosyalar dizinlerinin erişim listesini devralır: servis hesabı, `SYSTEM` ve yöneticiler. OpenRunner, başka bir hesabın okuyabildiği kimlik bilgisi dosyasını reddeder. Kaydın RSA anahtarı ayrıca bu makineye özel şifrelenir, bu yüzden dosyanın kopyası başka bir makinede işe yaramaz.

## Secret Maskeleme

OpenRunner aşağıdaki değerleri otomatik maskeler:

- Çok satırlı secret'lar dahil job mesajından gelen tüm job secret'ları.
- OAuth token'ları ve GitHub token girişleri.
- Proxy URL'sinde kullanıcı bilgisi varsa proxy kimlik bilgileri.
- Step sırasında `::add-mask::<secret>` komutuyla dinamik eklenen değerler.

Maskelenen değerler log blokları yüklenmeden veya canlı log akışına gönderilmeden önce `***` ile değiştirilir. `ACTIONS_STEP_DEBUG` ve `ACTIONS_RUNNER_DEBUG` tanılama flag değerleri bilinçli olarak maskeleme dışında bırakılır.

## Taşıma Katmanı Güvenliği (TLS)

- `rustls` + `aws-lc-rs` kriptografi altyapısını ve işletim sistemi sertifika deposunu (`rustls-platform-verifier`) kullanır.
- TLS session resumption kapalıdır.
- `update_url` kesin olarak `https://` şeması ister; query string veya fragment içeren URL'leri reddeder. İndirilen release artifact URL'leri için de `https://` zorunludur.
- Kendi kendini güncelleme sırasında HTTPS'den düşüren yönlendirmeler ve 5'ten fazla yönlendirme reddedilir.

## Host ve Servis Sertleştirme

### Linux (`systemd`)

`deploy/openrunner.service` unit dosyası ayrıcalıksız `openrunner` kullanıcısı ve systemd sandbox kurallarıyla çalışır:

- `ProtectSystem=strict`
- `ProtectHome=true`
- `ReadWritePaths=/var/lib/openrunner -/etc/openrunner`
- `NoNewPrivileges=true`
- `PrivateTmp=true`
- `ProtectKernelTunables=true`
- `ProtectControlGroups=true`
- `LockPersonality=true`
- `RestrictRealtime=true`

Host job'ları aynı kullanıcıyla ve aynı sandbox içinde çalışır. Bu yüzden host modundaki bir kaydın job'ı `config.toml` dosyasını, kayıtları ve kurulu binary'leri değiştirebilir. Container job'larına Docker socket'i bağlanır ve job bu socket üzerinden aynı dosyalara ulaşabilir. OpenRunner'ı yalnızca workflow'larına güvendiğiniz repository'ler için kaydedin.

`deploy/install.sh --host-sudo`, bir drop-in dosyasıyla `NoNewPrivileges`, `ProtectSystem`, `ProtectHome`, `ProtectKernelTunables`, `LockPersonality` ve `RestrictRealtime` ayarlarını kapatır. `openrunner` kullanıcısına da tüm komutlar için parolasız `sudo` verir. Bundan sonra host modundaki bir kaydın her job'ı komutları `root` olarak çalıştırabilir. Seçeneği yalnızca güvenilir workflow'lar çalıştıran kayıtlar için kullanın. `docker` grubu üyeliği `openrunner` kullanıcısına zaten `root` ile eşit erişim verir. Ayrıntı için [Host Job'larında `sudo`](installation.tr.md#host-joblarnda-sudo) bölümüne bakın.

SELinux enforcing sistemlerde `deploy/install.sh`, SELinux politikasını gevşetmeye gerek kalmadan `systemd`'nin binary çalıştırabilmesi için `<data_dir>/versions` dizinini `bin_t` olarak etiketler.

### Windows

[Başka bir hesap](installation.tr.md#servisin-hesab) seçmezseniz servis ve job'lar, yetkisi az olan `NT AUTHORITY\NetworkService` hesabıyla çalışır. Windows'ta `systemd` sandbox'ının karşılığı yoktur. Bu yüzden bir job `config.toml` dosyasını, kayıtları ve kurulu binary'leri değiştirebilir. Yönetici hesabıyla çalışan bir job bütün makineyi değiştirebilir. OpenRunner'ı yalnızca workflow'larına güvendiğiniz repository'ler için kaydedin.

### Prometheus Endpoint Bağlaması

`/metrics` endpoint'ini dış ağ arayüzlerine açmamak için `metrics_listen` ayarını loopback adresine (`127.0.0.1:9090` veya `[::1]:9090`) bağlayın.

### Web Arayüzü ve MCP Server

İkisi de varsayılan olarak kapalıdır. Açıkken şu kurallar geçerlidir:

- `web_listen` yalnızca loopback adresi kabul eder. Dışarıdan erişimde HTTPS'i aynı makinedeki bir reverse proxy sağlar.
- `config.toml` şifrenin yalnızca hash'ini (salt ile PBKDF2 ve SHA-256) ve MCP token'ının yalnızca hash'ini (rastgele token'ın SHA-256 değeri) tutar, çünkü bir host job'ı bu dosyayı okuyabilir.
- Servis, tanımadığı bir host adına gelen istekleri ve başka bir sitenin tarayıcınızdan gönderdiği istekleri reddeder.
- Yanlış şifrenin cevabı bir saniye sonra gelir. Kimsenin girişi kilitlenmez, bu yüzden bir saldırgan sizin girişinizi de kilitleyemez. Giriş yapılmadan gönderilen çok sayıda istek bütün bağlantıları doldurursa her yeni istek bunların en eskisini kapatır. Açık oturumların, MCP istemcilerinin ve merkeze bağlı sunucuların bağlantıları korunur.
- Oturumlar yalnızca bellekte durur. Oturum cookie'si `HttpOnly`, `Secure` ve `SameSite=Strict` özelliklidir.
- Açık bir oturum tek başına şifreyi, MCP token'ını ve [SSO ayarlarını](web-interface.tr.md#sso-ile-giris) değiştiremez. Bu değişikliklerin her biri şifreyi yeniden veya sağlayıcıda yeni bir giriş ister. MCP ve merkez bunları hiç değiştiremez.
- SSO ayarları ve client secret, veri dizinindeki `sso.json` dosyasında `0600` izniyle durur. Hiçbir sayfa, komut veya log secret'ı göstermez. Host job'ı aynı kullanıcıyla çalıştığı için bu dosyayı okuyabilir.
- Job log'ları metin olarak gösterilir. Özetlerde yalnızca Markdown ile başlık, tablo, liste, kod, `details` ve web bağlantısı gibi zararsız HTML etiketleri işlenir. Script'ler, stiller ve etiketlerin diğer özellikleri etkisizdir, resimler yüklenmez.

Başka sunucuları yöneten bir sunucuya giriş yapan kişi, hepsindeki işleri yönetir. Ayrıntılar: birden fazla sunucu için [Güvenlik](multiple-servers.tr.md#guvenlik).

Ayrıntılar: [Web Arayüzü ve MCP](web-interface.tr.md). Bir yapay zekâ istemcisi bağlamadan önce [Yapay Zekâ İstemcisine Erişim Vermeden Önce](web-interface.tr.md#yapay-zeka-istemcisine-erisim-vermeden-once) bölümünü okuyun.

## Job Yaşam Döngüsü Hook'ları

Servisin ortamında ilgili environment variable'lar tanımlandığında OpenRunner her job'ın başında ve sonunda özel host script'leri çalıştırır. Değişkenleri `systemd` unit'inin bir drop-in dosyasında `Environment=` ile, `LaunchAgent` plist'inde `EnvironmentVariables` altında veya Windows'ta servisin `Environment` değerinde tanımlayın.

| Environment Variable                | Adım Adı          | Ne Zaman Çalışır                                          |
|-------------------------------------|-------------------|-----------------------------------------------------------|
| `ACTIONS_RUNNER_HOOK_JOB_STARTED`   | `Set up runner`   | Job container başlatılmadan ve workflow adımlarından önce |
| `ACTIONS_RUNNER_HOOK_JOB_COMPLETED` | `Complete runner` | Workflow adımları ve container temizliğinden sonra        |

Bu environment variable'lar bütün kayıtların job'larında geçerlidir. Bir kayda kendi hook'unu vermek için değeri o kaydın [`extra_env`](configuration.tr.md#bir-kaydn-joblarna-environment-variable-verme) bölümüne yazın. O kaydın job'larında yalnızca bu hook çalışır, genel hook çalışmaz. Boş değer, hook'u o kayıt için kapatır.

`extra_env` web arayüzünden ve MCP'den değiştirilebilir. Bu yüzden giriş yapabilen veya MCP token'ını bilen herkes, sunucuda bulunan bir script'i servise çalıştırtabilir.

### Desteklenen Hook Script Uzantıları

Hook yolları mevcut bir dosyayı göstermeli ve desteklenen uzantılardan birine sahip olmalıdır:

- `.sh`: Host üzerinde `sh` / `bash` ile çalıştırılır.
- `.ps1`: Kuruluysa PowerShell (`pwsh`), değilse Windows PowerShell (`powershell`) ile çalıştırılır.
- `.js`: OpenRunner'ın `<data_dir>/externals` altındaki Node.js 24 runtime'ı ile çalıştırılır. OpenRunner bu runtime'ı bir hook ona ilk kez ihtiyaç duyduğunda indirir.

Hook script'leri de normal adımlar gibi workflow komutlarını (`GITHUB_ENV`, `GITHUB_PATH`, `::add-mask::`, `::warning::`, `::error::`) kullanabilir. Ön hook sıfır dışında çıkış kodu döndürürse job başarısız olur ve olağan adımlar atlanır. `if: always()` veya `if: failure()` gibi bir koşulu olan adım ise resmi runner'daki gibi yine çalışır. Bu yüzden hook, job'ın kendi kodunu çalıştırmasını engelleyemez: workflow'u yazan kişi hook'u aşabilir.
