# Web Arayüzü ve MCP

Çalışan servis bir web arayüzü ve bir MCP server sunabilir. İkisi de varsayılan olarak kapalıdır ve ikisi de aynı işlemleri yapar:

- her kaydın durumunu gösterir
- çalışan ve biten işleri, adımların log'larını ve özetlerini gösterir
- çalışan bir işi iptal eder
- `config.toml` ayarlarını değiştirir
- kayıt ekler ve siler
- OpenRunner'ın yeni sürümünü yükler
- servisi yeniden başlatır
- [diğer OpenRunner sunucularınızı](multiple-servers.tr.md) tek sayfadan gösterir ve yönetir

Web arayüzü tarayıcıda açılır. MCP server'ı Claude Code gibi bir yapay zekâ istemcisi kullanır. İkisi aynı adresi ve portu paylaşır, ancak giriş bilgileri ayrıdır. Birini açmadan diğerini kullanabilirsiniz.

!!! warning "Giriş yapan kişi runner'ı yönetir"
    Giriş yapabilen veya MCP token'ını bilen herkes, işlerin nerede çalışacağını değiştirebilir ve başka repository'ler ekleyebilir. Bu bilgileri sunucunun yönetici şifresi gibi koruyun.

## Web Arayüzünü Açma

1. Şifrenizin hash'ini oluşturun. Komut şifreyi iki kez sorar ve tek bir satır yazar. Şifre en az 15 karakter olmalıdır.

    === "Linux (`systemd`)"

        ```sh
        sudo -u openrunner openrunner web-password
        ```

    === "macOS (`LaunchAgent`)"

        ```sh
        OPENRUNNER_CONFIG="$HOME/.config/openrunner/config.toml" "$HOME/.local/bin/openrunner" web-password
        ```

    === "Windows"

        ```powershell
        openrunner web-password
        ```

2. `config.toml` dosyasına şu satırları ekleyin. Son satır, 1. adımdaki komutun yazdığı satırdır. Satırları ilk `[registrations.<ad>]` bölümünün üstüne koyun, çünkü TOML bir bölüm başlığının altındaki her satırı o bölüme ait sayar.

    ```toml
    web_listen = "127.0.0.1:8090"
    web_admin_user = "admin"
    web_admin_password_hash = "pbkdf2-sha256:600000:<salt>:<hash>"
    ```

3. `web_listen` yalnızca açılışta okunur. Bu yüzden çalışan iş yokken servisi bir kez yeniden başlatın:

    === "Linux (`systemd`)"

        ```sh
        sudo systemctl restart openrunner
        ```

    === "macOS (`LaunchAgent`)"

        ```sh
        launchctl kickstart -k "gui/$(id -u)/com.openrunner.agent"
        ```

    === "Windows"

        ```powershell
        Restart-Service openrunner
        ```

Ardından web arayüzünün adresi servis log'unda görünür. `web_listen` tanımlıysa, ancak ne giriş bilgisi ne de MCP token'ı varsa servis başlamaz.

Şifresi olan tek bir kullanıcı vardır. Kullanıcı adını veya şifreyi sonradan değiştirmek için **Ayarlar** sayfasında **Giriş** bölümünü açın. Değişiklik hemen geçerli olur ve şifreyle açılmış bütün oturumlar kapanır. `config.toml` dosyasını düzenlemek de aynı sonucu verir.

## SSO ile Giriş

Kişiler kurumlarının hesabıyla giriş yapabilir. Google Workspace, Microsoft Entra ID, Okta, Keycloak, Authentik ve GitLab gibi bütün OpenID Connect sağlayıcılarıyla çalışır. SAML desteklenmez.

Sağlayıcı tarayıcıyı `web_url` adresine geri gönderir. Bu yüzden önce [HTTPS ile genel adresi](#https-sunan-bir-reverse-proxy-ile) ayarlayın.

1. **Ayarlar** sayfasında **Giriş** bölümünü açın ve **SSO'yu ayarla** düğmesine basın. Pencere redirect URI'yi, örneğin `https://runner.example.com/sso/callback` adresini, ve back-channel logout URL'yi gösterir.
2. Sağlayıcınızda bu redirect URI ile bir web uygulaması kaydedin. Sağlayıcıda back-channel logout URL için bir alan varsa [ikinci adresi oraya yazın](#sso-ile-cks). Sağlayıcı size bir client ID ve bir client secret verir.
3. Sağlayıcının adresini, client ID'yi ve client secret'ı pencereye yazın:

    | Sağlayıcı          | Sağlayıcının adresi                                  |
    |--------------------|------------------------------------------------------|
    | Google Workspace   | `https://accounts.google.com`                        |
    | Microsoft Entra ID | `https://login.microsoftonline.com/<tenant ID>/v2.0` |
    | Okta               | `https://<kurumunuz>.okta.com`                       |
    | Keycloak           | `https://<sunucu>/realms/<realm>`                    |
    | Authentik          | `https://<sunucu>/application/o/<uygulama>/`         |
    | GitLab             | `https://gitlab.com` veya kendi sunucunuzun adresi   |

4. Kimlerin girebileceğini her satıra bir tane olacak şekilde yazın: bir e-posta adresi veya o domain'deki herkes için bir domain. Domain, alt domain'lerini kapsamaz.
5. Web arayüzünün şifresiyle kaydedin. Servis sağlayıcıya hemen sorar. Sağlayıcı cevap vermezse hiçbir şey kaydedilmez.

Giriş sayfasında şifrenin üstünde **SSO ile giriş yap** düğmesi görünür. Servisi yeniden başlatmanız gerekmez.

- **Yetki**: Giriş yapan herkes yöneticinin yapabildiği her şeyi yapabilir. Servis log'u giriş yapan her kişiyi yazar.
- **Oturum**: Oturum, girişten 12 saat sonra kapanır. Kişiyi listeden çıkardığınızda, SSO'yu kapattığınızda veya sağlayıcı [çıkışı bildirdiğinde](#sso-ile-cks) hemen kapanır.
- **Şifre**: Şifreyle giriş ikinci yol olarak kalır. Sağlayıcı çalışmadığında onu kullanırsınız.
- **Gruplar**: Listede yalnızca adresler ve domain'ler bulunur. Sağlayıcıdaki gruplar okunmaz.
- **Doğrulanmış adres**: Sağlayıcının, adresi doğruladığını bildirmesi gerekir. Microsoft Entra ID bunu bildirmez. Bu yüzden orada yalnızca tek bir tenant'ın adresi kabul edilir, çünkü o tenant'taki adresleri kendi yöneticiniz belirler. Google'da şirket adresinizle açılmış kişisel bir hesap reddedilir. Authentik, siz [bunu değiştirene kadar](https://docs.goauthentik.io/add-secure-apps/providers/oauth2/verify-email-address/) her adresi doğrulanmamış olarak bildirir.

### SSO ile Çıkış

**Web arayüzünde**: **Çıkış yap** düğmesi önce buradaki oturumu kapatır, ardından sağlayıcının çıkış sayfasını açar. Bu olmasaydı aynı tarayıcıyı kullanan başka biri şifre yazmadan yeniden girebilirdi. Sağlayıcı onay isteyebilir ve kişinin başka uygulamalardaki ve tarayıcılardaki oturumlarını da kapatabilir. Ardından tarayıcıyı redirect URI'ye geri gönderir. Bazı sağlayıcılarda bunun için ayrı bir liste vardır. Aynı redirect URI'yi oraya da yazın. Keycloak'ta bu listenin adı **Valid post logout redirect URIs**'dir. Liste boşsa bir şey yapmanız gerekmez. Adres listede yoksa sağlayıcı hata gösterir ve kişinin oradaki oturumu açık kalır. Google'da böyle bir sayfa yoktur, bu yüzden orada yalnızca buradaki oturum kapanır.

**Sağlayıcıda**: Kişi sağlayıcıda çıkış yaptığında veya oradaki yönetici oturumu sonlandırdığında ya da hesabı kapattığında, sağlayıcı bunu servise hemen bildirebilir. Web arayüzündeki oturum o anda kapanır. Bildirim olmazsa oturum 12 saate kadar açık kalabilir.

Back-channel logout URL'yi, örneğin `https://runner.example.com/sso/backchannel-logout` adresini, sağlayıcıdaki uygulamanın ayarlarına yazın. Sağlayıcının bu adrese ulaşabilmesi gerekir. Adresi önceden kaydettiğiniz bir uygulamaya da ekleyebilirsiniz. Sunucuda hiçbir şeyi değiştirmezsiniz.

- Sağlayıcı bildirimi `RS256` ile imzalamalıdır. OpenID Connect'in varsayılanı budur. Servis, imzası doğru olmayan veya bitiş zamanını (`exp`) taşımayan bildirimi reddeder.
- Keycloak'ta bu alanın adı **Backchannel logout URL**'dir.
- Google ve Microsoft Entra ID'nin belgelerinde back-channel logout bulunmaz. Orada oturum, 12 saat sonra veya kişiyi listeden çıkardığınızda kapanır.
- SSO'yu kapattığınızda adresi sağlayıcıdan da silin. Sağlayıcı, reddedilen her bildirimi hata olarak gösterebilir.
- `log_level = "debug"` ayarıyla servis log'u, bildirimin neden reddedildiğini yazar.

### Bir Değişikliği Onaylama

Yeni şifre, yeni MCP token'ı, SSO ayarlarındaki değişiklik ve [başka bir sunucu](multiple-servers.tr.md) için oluşturulan kod onay ister. Şifreyle giriş yapan kişi şifreyi yeniden yazar. SSO ile giriş yapan kişi SSO'ya yeniden giriş yapar ve ardından tek bir değişiklik için 5 dakikası olur.

Microsoft Entra ID'de önce app registration'ın ID token'ına isteğe bağlı `auth_time` claim'ini ekleyin (**Token configuration**, **Add optional claim**). Claim eklenmezse Entra ID kişinin ne zaman giriş yaptığını bildirmez ve servis onayı reddeder. Girişin kendisi bu claim olmadan da çalışır.

!!! note "Google ve GitLab"
    Bu ikisi, kişinin şifresini en son ne zaman yazdığını bildirmez. Orada oturumunuz açıksa onay, şifre sorulmadan verilebilir.

## Web Arayüzüne Girme

`web_listen` yalnızca `127.0.0.1` veya `[::1]` gibi bir loopback adresi kabul eder. Bu yüzden başka makineler porta ulaşamaz. Sayfayı başka bir makineden açmanın iki yolu vardır.

### SSH Tüneli ile

```sh
ssh -L 8090:127.0.0.1:8090 <kullanıcı>@<sunucu>
```

Tüneli açık tutun ve `http://127.0.0.1:8090` adresine gidin. İki tarafta da aynı port numarasını kullanın, çünkü servis başka bir port için gelen istekleri reddeder.

Safari, HTTPS olmayan adreslerde oturumu saklamaz. Tünel için Chrome veya Firefox ya da HTTPS sunan bir reverse proxy kullanın.

### HTTPS Sunan Bir Reverse Proxy ile

Aynı makineye bir reverse proxy kurun ve adresini `config.toml` dosyasına yazın:

```toml
web_url = "https://runner.example.com"
```

`web_url`, yol içermeyen bir `https://` adresidir. Servis yalnızca `Host` header'ı `web_url` adresinin host'u veya kendi loopback adresi olan isteklere cevap verir. Varsayılan olarak Caddy birincisini, nginx ikincisini gönderir. Bu yüzden ikisinde de `Host` için ayar gerekmez.

=== "Caddy"

    ```text
    runner.example.com {
        reverse_proxy 127.0.0.1:8090
    }
    ```

=== "nginx"

    ```nginx
    location / {
        proxy_pass http://127.0.0.1:8090;
    }
    ```

Proxy, 80 numaralı porta gelen herkesi HTTPS adresine yönlendirmelidir. `http://` ile açılan sayfada giriş yapılamaz.

## Web Arayüzünü Kullanma

Arayüzün dili tarayıcınıza, teması sisteminize göre seçilir. İkisini de her sayfanın üstündeki iki düğmeyle değiştirebilirsiniz. Düğmelerin yanındaki arama alanı kayıtları, repoları ve ayarları bulur. `/` tuşu sizi bu alana götürür.

| Sayfa        | Yapabilecekleriniz                                                                                                                                                                                                                                                                             |
|--------------|------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------|
| **Şu an**    | Çalışan her işi adımlarından oluşan bir hat olarak ve log'unun son satırlarıyla görürsünüz. Hata veren işler ilk hatalarıyla birlikte, son biten işler de yanlarında listelenir                                                                                                                |
| **İşler**    | İşleri duruma, repoya ve kayda göre filtrelersiniz. Bir işin adımlarını, log'larını ve özetlerini açar, çalışan adımı canlı izler veya işi iptal edersiniz                                                                                                                                     |
| **Kayıtlar** | Kayıtlarda arama yapar veya yalnızca sorunlu olanları gösterirsiniz. Bir kaydı açınca işlerini görür, kendi ayarlarını değiştirir veya kaydı silersiniz. GitHub'da veya `https` kullanan bir [Gitea veya Forgejo sunucusunda](gitea.tr.md) repository, organization veya enterprise eklersiniz |
| **Hesaplar** | Sunucuyu [GitHub hesabınıza](github-app.tr.md) veya bir organization'a bağlar, repolarını seçer ve hesabı çıkarırsınız                                                                                                                                                                         |
| **Ayarlar**  | `config.toml` dosyasındaki, bütün sunucuda geçerli ayarları ve şifre, SSO ve MCP token'ı ile giriş bilgilerini değiştirirsiniz. Sayfa, yeniden başlatmayı veya sonraki komutu bekleyen ayarları belirtir ve bir environment variable'ın belirlediği ayarları kilitler                          |
| **Sistem**   | Sürümü ve makineyi görür, yeni sürümü yükler veya servisi yeniden başlatırsınız                                                                                                                                                                                                                |

- **Birden fazla sunucu**: Bu sunucuya [başka sunucular](multiple-servers.tr.md) bağlıysa sayfalar hepsinin işlerini ve kayıtlarını sunucu adıyla gösterir. **Sistem** sayfasının yerini **Sunucular** sayfası alır.
- **Oturum**: Şifreyle açılan oturum son kullanımdan 7 gün sonra, [SSO](#sso-ile-giris) ile açılan oturum girişten 12 saat sonra kapanır. Servis yeniden başlayınca da kapanır. Oturum siz çalışırken kapanırsa sayfa yazdıklarınızı saklar ve SSO girişi yeni bir sekmede açılır.
- **Başlıyor**: Servis açıldıktan sonra temizlik yaparken kayıtlar "başlıyor" durumunda görünür. Temizlik bitene kadar iş alınmaz. Ayrıntılar: [Açılışta Crash Cleanup](observability-and-maintenance.tr.md#aclsta-crash-cleanup).
- **Bekliyor**: [Yeni iş sınırlarından](configuration.tr.md#sunucudaki-job-saysn-snrlama) biri dolunca **Şu an** sayfası nedenini yazar, **Kayıtlar** sayfası da boştaki her kaydı "Bekliyor" olarak gösterir. GitHub bu kaydı Offline gösterebilir.
- **İşler**: Sayfa, web arayüzü veya MCP server açıkken bu servisin çalıştırdığı işleri gösterir. Ayrıntılar: [İş Geçmişi](observability-and-maintenance.tr.md#is-gecmisi).
- **Kayıtlar**: Her işlemde bir registration token, removal token veya personal access token (PAT) girersiniz. Servis token'ı yalnızca o işlemde kullanır ve kaydetmez. Buradan silinen kaydın `config.toml` içindeki kendi ayarları da silinir. `openrunner remove` bu ayarları dosyada bırakır.
- **Ayarlar**: Arama alanı bir ayarı `config.toml` içindeki adıyla da bulur. Sayfa bu adı, ayarın üzerine geldiğinizde gösterir. Kaydedilen değişiklik dosyadaki yorumları korur. Servis bir değişiklikle başlayamayacaksa değişiklik reddedilir ve dosya olduğu gibi kalır.
- **Yeniden başlatma ve güncelleme**: Servis yeni iş almaz, çalışan işlerin bitmesini bekler ve ardından yeniden başlar. Ayrıntılar: [Web Arayüzünden Güncelleme](updating-and-troubleshooting.tr.md#web-arayuzunden-guncelleme).

### Ayarlar Sayfası Değiştirmeye İzin Vermiyorsa

Servisin `config.toml` dosyasının dizinine yazabilmesi gerekir. Linux'ta web arayüzünden önceki kurulumlar bu izni vermez. Yeni `deploy/install.sh` betiğini bir kez çalıştırın. Ardından çalışan iş yokken servisi `sudo systemctl restart openrunner` ile yeniden başlatın. `openrunner update`, `systemd` unit'ini değiştirmez.

## MCP Server'ı Açma

Web arayüzü açıksa **Ayarlar** sayfasında **Giriş** bölümünü açın ve **Yeni token oluştur** düğmesine basın. Pencere adresi ve token'ı bir kez gösterir. Token hemen geçerli olur.

Web arayüzü kapalıysa sunucuda şunları yapın:

1. Bir token oluşturun. Komut token'ı bir kez gösterir ve `config.toml` için token'ın hash'ini içeren satırı yazar:

    === "Linux (`systemd`)"

        ```sh
        sudo -u openrunner openrunner mcp-token
        ```

    === "macOS (`LaunchAgent`)"

        ```sh
        OPENRUNNER_CONFIG="$HOME/.config/openrunner/config.toml" "$HOME/.local/bin/openrunner" mcp-token
        ```

    === "Windows"

        ```powershell
        openrunner mcp-token
        ```

2. Satırı `config.toml` dosyasına, ilk `[registrations.<ad>]` bölümünün üstüne ekleyin:

    ```toml
    web_listen = "127.0.0.1:8090"
    mcp_token_hash = "sha256:<hash>"
    ```

3. `web_listen` satırını yeni eklediyseniz servisi bir kez yeniden başlatın. `web_listen` ile çalışan bir servis token'ı yeniden başlatmadan alır.

MCP server'ın adresi `<web arayüzünün adresi>/mcp` biçimindedir. Örneğin `http://127.0.0.1:8090/mcp` veya `https://runner.example.com/mcp`. [SSH tüneli ve reverse proxy](#web-arayuzune-girme) bu adreste de aynı şekilde çalışır.

Token'ı kaybederseniz aynı yolla yenisini oluşturun. Eski token o anda geçersiz olur. Şifre, token veya SSO ayarları değişince, GitHub hesabı bağlamak için açılmış adres ve başka bir sunucu için üretilmiş kod da geçersiz olur.

### İstemciyi Bağlama

Server, Streamable HTTP ile `2026-07-28` protokol sürümünü kullanır. Yalnızca daha eski sürümleri bilen istemci, bu sürümü bildiren bir hata alır. İstemci token'ı `Authorization` header'ında gönderir.

Claude Code:

```sh
claude mcp add --transport http openrunner http://127.0.0.1:8090/mcp --header "Authorization: Bearer <token>"
```

JSON ile ayarlanan istemciler genellikle şu biçimi kullanır:

```json
{
  "mcpServers": {
    "openrunner": {
      "type": "http",
      "url": "http://127.0.0.1:8090/mcp",
      "headers": { "Authorization": "Bearer <token>" }
    }
  }
}
```

### Tool'lar

| Tool                    | Değişiklik yapar mı? | Ne yapar?                                                                                         |
|-------------------------|----------------------|---------------------------------------------------------------------------------------------------|
| `get_status`            | Hayır                | Sürümü, varsa yeni sürümü, kayıtları ve yeni iş alınmıyorsa nedenini gösterir                     |
| `list_servers`          | Hayır                | Bu sunucuya bağlı [diğer sunucuları](multiple-servers.tr.md) gösterir                             |
| `list_jobs`             | Hayır                | Geçmişteki işleri listeler, bir sayfada 25 iş vardır. Duruma, repoya ve kayda göre filtreler      |
| `get_job`               | Hayır                | Bir işi, adımlarını ve hatalarını gösterir                                                        |
| `get_step_log`          | Hayır                | Bir adımın log'unu en çok 32 KiB'lık parçalarla okur                                              |
| `get_step_summary`      | Hayır                | Bir adımın özetini en çok 32 KiB'lık parçalarla okur                                              |
| `cancel_job`            | Evet                 | Çalışan bir işi iptal eder                                                                        |
| `get_settings`          | Hayır                | Ayarları ve her değişikliğin ne zaman uygulandığını gösterir                                      |
| `change_settings`       | Evet                 | `config.toml` ayarlarını değiştirir                                                               |
| `add_registration`      | Evet                 | Repository, organization veya enterprise ekler                                                    |
| `connect_github_app`    | Evet                 | Servisi bir GitHub hesabına ve oradaki [App](github-app.tr.md)'e bağlayan sayfanın adresini verir |
| `read_github_app`       | Evet                 | GitHub'da seçilen repoları hemen okur                                                             |
| `remove_github_account` | Evet                 | Bir GitHub hesabının bağlantısını bitirir ve servisin onun için eklediği kayıtları kapatır        |
| `remove_registration`   | Evet                 | Kaydı ve `config.toml` içindeki kendi ayarlarını siler                                            |
| `install_update`        | Evet                 | `get_status` tool'unun gösterdiği yeni sürümü yükler                                              |
| `get_operation`         | Hayır                | Son kayıt ekleme, kayıt silme veya sürüm yükleme işleminin sonucunu gösterir                      |
| `restart_service`       | Evet                 | Çalışan işler bitince servisi yeniden başlatır                                                    |

Tool'lar `server` alanında başka bir sunucunun adını alır. `list_servers` ve GitHub hesaplarının üç tool'u bu alanı almaz. Alan verilmezse tool bu sunucuda çalışır.

### Yapay Zekâ İstemcisine Erişim Vermeden Önce

- **GitHub token'ı yapay zekâ sağlayıcısına gider.** Kayıt eklemek veya silmek için GitHub token'ını istemciye verirsiniz. Token, yapay zekâ modelinin sağlayıcısına gönderilir ve konuşma geçmişinde kalır. Registration token veya removal token kullanın, çünkü bu token'lar yalnızca bir saat geçerlidir. PAT ise süresi dolana veya siz iptal edene kadar geçerli kalır. PAT kullanacaksanız kaydı web arayüzünden ekleyin.
- **Yapay zekâ, işlerin yazdığı metinleri okur.** İş adları, log'lar ve özetler workflow'lardan gelir. Bir pull request bu metinlere yapay zekâ için talimat yazabilir. İstemciyi, değişiklik yapan bir tool'u kullanmadan önce size soracak şekilde ayarlayın.