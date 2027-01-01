# Birden Fazla Sunucuyu Tek Merkezden Yönetme

Birden fazla OpenRunner sunucusunu tek web arayüzünden yönetebilirsiniz. Sunucularınızdan biri merkez olur. Diğerleri, örneğin ikinci bir Linux sunucu, bir Windows bilgisayar ve bir Mac, bu merkeze bağlanır. Merkez eskisi gibi iş çalıştırmaya devam eder.

- Bütün sunucuların çalışan ve biten işlerini, kayıtlarını ve ayarlarını tek yerde görürsünüz.
- [GitHub hesaplarınızı](github-app.tr.md) tek bir sunucuya bağlar ve repoları bir kez seçersiniz. Her sunucu bu repolar için kayıt alır.
- Her sunucu GitHub ile kendisi konuşur. Merkez kapalıyken diğer sunucuların işleri ve kayıtları sürer. Yalnızca ortak sayfa ve repo seçimindeki değişiklikler bekler.

## Gerekenler

- Merkezde kullanıcı adı ve şifresi olan bir [web arayüzü](web-interface.tr.md) ve `web_url` ayarında bir `https` adresi bulunur.
- Diğer sunucularda OpenRunner [kuruludur](installation.tr.md) ve bu adrese ulaşabilirler. Bağlantıyı kendileri açtıkları için açık porta, web arayüzüne veya kendi şifrelerine ihtiyaç duymazlar.
- Bir sunucu tek bir merkeze bağlanır. Merkez olan sunucu başka bir merkeze bağlanamaz.

Caddy bu bağlantıyı ayar gerekmeden geçirir. nginx için bir `location` ekleyin:

```nginx
location = /api/member/link {
    proxy_pass http://127.0.0.1:8090;
    proxy_http_version 1.1;
    proxy_set_header Upgrade $http_upgrade;
    proxy_set_header Connection "upgrade";
}
```

## Sunucu Ekleme

1. Merkezin web arayüzünü açın. **Sistem** sayfasında, başka sunucularınız varsa **Sunucular** sayfasında **Sunucu ekle** düğmesine basın.
2. Web arayüzünün şifresini yazın veya [SSO ile yeniden giriş yapın](web-interface.tr.md#bir-degisikligi-onaylama). Sayfa bir komut ve bir kod gösterir. Kod tek bir sunucu için ve 10 dakika geçerlidir.
3. Komutu diğer sunucuda çalıştırın ve sorduğunda kodu yazın:

    === "Linux (`systemd`)"

        ```sh
        sudo -u openrunner openrunner join https://runner.example.com
        ```

    === "macOS (`LaunchAgent`)"

        ```sh
        OPENRUNNER_CONFIG="$HOME/.config/openrunner/config.toml" "$HOME/.local/bin/openrunner" join https://runner.example.com
        ```

    === "Windows"

        ```powershell
        openrunner join https://runner.example.com
        ```

Çalışan servis, yeniden başlatmaya gerek kalmadan 5 saniye içinde bağlanır. Sunucu, bilgisayarının adıyla görünür. Merkezde bu adda bir sunucu varsa komuta `--name <ad>` ekleyin.

[MCP server](web-interface.tr.md#mcp-server-acma) kullanan bir yapay zekâ istemcisi kod alamaz.

## Bir Sunucunun Alacağı Repolar

Yeni sunucu, GitHub'da seçtiğiniz bütün repoları alır. Bunu sunucunun **Sunucular** altındaki sayfasından değiştirebilirsiniz:

| Seçim                                 | Sunucunun aldığı                                       |
|---------------------------------------|--------------------------------------------------------|
| **Bütün repolar**                     | App'in bütün repoları                                  |
| **Yalnızca private repolar**          | Sonradan public olan reponun kaydı bu sunucuda kapanır |
| **Yalnızca** bir hesabın **repoları** | Tek bir hesabın veya organization'ın repoları          |

Kayıtların adı `<sunucu>-<repo>` biçimindedir. Bir sunucuda kendi eklediğiniz kayıtlar olduğu gibi kalır ve o repolar orada ikinci bir kayıt almaz.

Diğer sunucunun kendi GitHub hesapları varsa, sunucu merkeze bağlı olduğu sürece bunlar okunmaz. Hesaplar bağlı kalır ve kayıtları çalışmaya devam eder.

Merkez, hesaplarından birini okuyamazsa hiçbir sunucuya yeni liste gitmez. Hesap yeniden okunana veya siz onu çıkarana kadar sunucularda hiçbir şey değişmez. Bir sunucu, merkezi için 10.000 kayıt tutabilir. Eski bir sürüm 1.000 kayıt tutabilir: daha fazlası için ona bir kural verin veya onu güncelleyin.

## Label'lar: İşi Hangi Sunucu Çalıştırır

GitHub bir işi, `runs-on` içindeki bütün label'lara sahip boş bir runner'a verir. İşletim sistemi yazmayan bir iş bu yüzden yanlış sistemde başlayabilir. Bunu önlemek için `openrunner` label'ını (veya merkezin `label` ayarındaki adı) yalnızca işletim sistemi ve işlemcisi merkezle aynı olan sunucular alır. Diğerleri kendi sistemlerinin label'larını taşır:

| Sunucu                      | `runs-on`                                                      |
|-----------------------------|----------------------------------------------------------------|
| Merkezle aynı tür           | `[self-hosted, openrunner]`                                    |
| x64 veya ARM Linux          | `[self-hosted, Linux, X64]`, `[self-hosted, Linux, ARM64]`     |
| x64 veya ARM Windows        | `[self-hosted, Windows, X64]`, `[self-hosted, Windows, ARM64]` |
| Apple Silicon işlemcili Mac | `[self-hosted, macOS, ARM64]`                                  |

`[self-hosted, openrunner]` yazan workflow'ları, sunucu eklediğinizde değiştirmeniz gerekmez.

Bu kural, sunucunun merkez için açtığı kayıtlarda geçerlidir. Bir sunucuda token ile eklediğiniz kayıt, o sunucunun `label` ayarındaki adı alır.

## Merkezin Bir Sunucuda Yapabildikleri

Merkez, o sunucunun kendi web arayüzünde yapılabilenleri yapar: işleri ve log'ları okur, iş iptal eder, ayar değiştirir, kayıt ekler ve siler, güncelleme yükler ve servisi yeniden başlatır. İki şey yalnızca sunucunun kendisinde değiştirilebilir:

- kullanıcı adı, şifre, SSO ayarları ve MCP token'ı
- bir kaydın environment variable'ları (`extra_env`), çünkü bunlar herhangi bir programı, örneğin bir [hook](security-and-hooks.tr.md#job-yasam-dongusu-hooklar)'u başlatabilir

**Sunucular** sayfasındaki **Hepsini güncelle** düğmesi, yeni sürümü yükleyebilen bütün sunucuları günceller. Her sunucu sürümü kendisi indirir ve imzasını kendisi denetler. Bir sunucudaki hata diğerlerini durdurmaz.

MCP tool'ları `server` alanında bir sunucu adı alır. `list_servers` tool'u adları gösterir. Bu alan verilmezse tool merkezde çalışır.

!!! warning "Merkezi yöneten kişi bütün sunuculardaki işleri yönetir"
    Merkeze giriş yapabilen veya merkezin MCP token'ını bilen herkes, her sunucuya kendi reposunu ekleyip işlerini orada çalıştırabilir. Bu bilgileri bütün sunucuların yönetici şifresi gibi koruyun.

## Güvenlik

- **Anahtarlar**: GitHub App'lerin private key'leri merkezde kalır. Sunucu her yeni kayıt için merkezden bir registration token ister. Merkez bu token'ı yalnızca o sunucunun kuralına uyan repolar için verir. Her kaydın anahtarı kendi sunucusunda kalır.
- **Sunucunun kimliği**: Sunucu merkeze `<data_dir>/center.json` dosyasıyla bağlanır. Merkez, `<data_dir>/servers.json` dosyasında bu kimliğin yalnızca hash'ini saklar. `host` modunda çalışan bir iş, servisin dosyalarını okuyabilir. Bu dosyayla, sunucunun alabildiği repolara kendi runner'ını ekleyebilir. İşlerine artık güvenmediğiniz sunucuyu merkezden çıkarın. Kimliği hemen geçersiz olur.
- **Sunucudan gelen cevaplar**: Merkez bunları yabancı bir metin olarak ele alır. Bir sunucu merkezde hiçbir işlem başlatamaz.

## Sunucuyu Çıkarma

- **Merkezden**: Sunucuyu **Sunucular** altında açın ve **Sunucuyu çıkar** düğmesine basın. Kapalı olan sunucu bunu bir sonraki bağlantısında öğrenir.
- **Sunucudan**: `openrunner leave` komutunu çalıştırın. Merkeze ulaşılamıyorsa sunucuyu merkezden de çıkarın.

Sunucu, çalışan işlerini bitirir ve merkez için açtığı kayıtları kapatır. Kendi eklediğiniz kayıtlar kalır. GitHub, kapanan kayıtları siz oradan silene kadar offline gösterebilir. Sunucu böyle bir repoyu kendi GitHub App'inden veya bir merkezden yeniden aldığında aynı satırı devralır.

Kayıtlar yalnızca bu yolla kapanır. Merkezin kapalı olması, kopan bağlantı veya proxy hatası hiçbir kaydı kapatmaz.

Bir sunucuyu başka bir merkeze taşımak için önce `openrunner leave`, ardından yeni adresle `openrunner join` komutunu çalıştırın. Merkez kalıcı olarak kaybolduysa da aynısını yapın.

## Sorun Giderme

- **Kod kabul edilmiyor**: Kod kullanılmıştır, 10 dakikadan eskidir veya daha yeni bir kod oluşturulmuştur. Yeni bir kod oluşturun.
- **Adresteki program sunucu kabul eden bir OpenRunner değil**: Adres başka bir programa, bu özelliği olmayan bir OpenRunner'a veya web arayüzünde şifresi olmayan bir OpenRunner'a gider.
- **Sunucu bağlı değil**: Sunucuda [`openrunner status`](cli.tr.md#openrunner-status) komutu merkezi ve bağlantının açık olup olmadığını gösterir. Nedeni servis log'unda `No connection to the center` ile başlayan satırda yazar. Servis en geç bir dakika sonra kendisi yeniden dener.
- **Bir repo kayıt almıyor**: App ile ilgili [sorun giderme](github-app.tr.md#bir-sorun-oldugunda) bölümüne bakın. Sunucunun log satırlarında GitHub App yerine merkez yazar.
- **Sayfa, sunucunun sürümünün eski olduğunu yazıyor**: O sunucuyu güncelleyin.