# GitHub App ile Kayıt

Sunucu, kayıtlarını kendisi ekleyebilir. Sunucuyu bir kez GitHub hesabınıza bağlarsınız. Ardından repoları GitHub'da seçersiniz ve sunucu her repo için bir kayıt ekler. Sunucuda token yazmazsınız.

Token ile eklediğiniz kayıtlar, App'in kayıtlarının yanında eskisi gibi çalışır.

Bir sunucuya [birden fazla hesap](#birden-fazla-hesap) bağlayabilirsiniz, örneğin kendi hesabınızı ve iki organization'ı.

[Birden fazla sunucunuz](multiple-servers.tr.md) varsa hesapları merkeze bağlarsınız. Diğer sunucular da bu repoları alır.

## Nasıl Çalışır

1. **Bağlama**: Sunucu, GitHub'dan hesapta private bir GitHub App oluşturmasını ister. Bunu tarayıcıda onaylarsınız. App yalnızca bu sunucuya ve bu hesaba aittir.
2. **Repoları seçme**: GitHub'da App'i hesaba kurarsınız ve bütün repoları veya bazılarını seçersiniz.
3. **Sunucu kayıtları ekler**: Servis, App'in hangi repoları görebildiğini 5 dakikada bir okur. Bu sunucuda kaydı olmayan her repo için bir kayıt ekler.
4. **Kullanma**: Böyle bir repoda `runs-on: [self-hosted, openrunner]` yazan job bu sunucuda çalışır.

İlk okuma, servis başladıktan 20 saniye sonra yapılır. Siz App'i bağlarken servis 5 saniyede bir okur, bu yüzden kayıtlar repoları seçmenizden hemen sonra eklenir. Bu sık okuma en fazla 10 dakika sürer. Ondan sonra, yeni seçtiğiniz bir reponun kaydı en geç 5 dakika içinde eklenir.

## Sunucuyu Bağlama

Şu üç yoldan birini kullanın.

- **Web arayüzü**: **Hesaplar** sayfasını açın, **Hesap ekle** düğmesini seçin ve kendi hesabınızı veya bir organization'ı seçin.
- **Komut satırı**: Sunucuda [`openrunner app connect`](cli.tr.md#openrunner-app-connect) komutunu çalıştırın ve yazdırdığı adresi açın. Organization için `--organization <ad>` ekleyin.
- **MCP**: `connect_github_app` tool'u bir adres verir. Organization için adını `organization` alanına yazın. Adresi tarayıcıda açın. `web_url` ayarlıysa adres onunla başlar. Ayarlı değilse tarayıcı, servise yapay zekâ istemcisiyle aynı adresten ulaşmalıdır.

Komutun ve tool'un verdiği adres bir saat geçerlidir ve bir kez kullanılır. Bir organization'ı bağlamak için onun sahibi (owner) olmalısınız.

GitHub sizden art arda iki şey ister: App'i oluşturmanızı ve repolarını seçmenizi. Sunucu, tarayıcıyı ilk sayfadan ikincisine kendisi götürür. Orada repoları seçin ve **Install** düğmesine basın. Siz bunu yapana kadar **Hesaplar** sayfası ve [`openrunner status`](cli.tr.md#openrunner-status) bir adım kaldığını yazar ve o sayfanın adresini gösterir.

Seçimi sonradan değiştirebilirsiniz: **Hesaplar** sayfasında hesabın yanındaki **Repoları seç** düğmesine basın. GitHub'da aynı sayfa **Settings**, **Applications**, **Installed GitHub Apps**, **Configure** altındadır. Organization'da ise kendi ayarlarında **Third-party Access**, **GitHub Apps** altındadır.

App'i web arayüzünde, `https` kullanan bir adresten bağladıysanız GitHub sizi her seçimden sonra **Hesaplar** sayfasına geri getirir ve sunucu repoları hemen okur. Diğer durumlarda GitHub'da kalırsınız ve sunucu değişikliği kendisi bulur. MCP'nin `read_github_app` tool'u da hemen okunmasını ister.

## Birden Fazla Hesap

Her hesap kendi private App'ini alır, bu yüzden App'i başka kimse kuramaz. Bir sunucuya 50 hesap bağlanabilir ve her hesap sunucuya 1.000 repo verebilir.

- **Her hesap ayrı okunur**: Sunucu bir hesabı okuyamazsa o hesabın kayıtları olduğu gibi kalır, diğer hesaplar çalışmayı sürdürür. **Hesaplar** sayfası nedenini hesabın yanında gösterir.
- **Adlar**: İki hesapta aynı adda repo olabilir. İkinci kayıt `<sunucu>-<hesap>-<repo>` adını alır. Var olan kayıtların adı değişmez.
- **Aynı hesap ikinci kez**: Sunucu zaten bağlı olan bir hesabı reddeder. GitHub o ana kadar yeni App'i oluşturmuş olur, bu App'i GitHub'da silin.

### Hesabı Çıkarma

**Hesaplar** sayfasında hesabın yanındaki **Çıkar** düğmesine basın veya MCP'nin `remove_github_account` tool'unu kullanın. Sunucu App'in anahtarını siler. Bu hesap için eklediği kayıtları, çalışan işleri bitince kapatır. `github_app_sync` kapalıyken de kapatır. Token ile eklediğiniz kayıtlar kalır.

App'in kendisi GitHub'da durur. Onu **Settings**, **Developer settings**, **GitHub Apps** altından silin. Hesabı yeniden bağlarsanız kayıtlar eski adlarıyla geri gelir.

## Sunucu Seçiminizle Ne Yapar

| GitHub'da yaptığınız                     | Sunucunun yaptığı                                                           |
|------------------------------------------|-----------------------------------------------------------------------------|
| Bir repoyu seçmek                        | `<sunucu>-<repo>` adıyla bir kayıt ekler                                    |
| Bu sunucuda kaydı olan bir repoyu seçmek | Hiçbir şey yapmaz; sizin eklediğiniz kayıt tek kayıt olarak kalır           |
| Bir repoyu seçimden çıkarmak             | O repo için eklediği kaydı kaldırır; orada çalışan job normal biçimde biter |
| App'i hesaptan kaldırmak                 | Eklediği bütün kayıtları kaldırır                                           |
| Bir reponun adını değiştirmek            | Kaydını eski adıyla ve kendi ayarlarıyla korur                              |
| Hesabın adını değiştirmek                | Kayıtları korur, yeni kayıt eklemez; nedeni **Hesaplar** sayfasında yazar   |

- **Sizin kayıtlarınız**: Sunucu, token ile eklediğiniz bir kaydı hiçbir zaman kaldırmaz ve değiştirmez.
- **Bir kaydın ayarları**: App'in eklediği kayıt, `config.toml` ayarlarını diğer kayıtlar gibi kullanır. Ona `[registrations.<ad>]` bölümünde kendi değerlerini verebilirsiniz. Sunucu kaydı kaldırdığında bu değerler yerinde kalır. Repoyu yeniden seçtiğinizde kayıt aynı değerlerle geri gelir.
- **GitHub'daki satır**: Bir repoyu seçimden çıkardığınızda App o repoya artık ulaşamaz. O reponun runner listesinde sunucunun satırı offline olarak kalır. Satırı oradan silebilir veya bırakabilirsiniz: repoyu burada veya bir [merkezde](multiple-servers.tr.md) yeniden seçtiğinizde sunucu aynı satırı devralır.
- **Kendi kaldırdığınız kayıt**: Reposu seçili kaldığı sürece sunucu onu sonraki okumada yeniden ekler. Önce repoyu GitHub'da seçimden çıkarın.
- **Repo başına bir bağlantı**: Her kayıt GitHub'a bir açık bağlantı tutar ve aynı anda bir job çalıştırır. "All repositories" seçeneğinde sunucu, hesabın her reposu için bir kayıt ekler.

## Kendiliğinden Kaydı Kapatma

`github_app_sync` ayarı varsayılan olarak açıktır. `github_app_sync = false` iken sunucu kendiliğinden kayıt eklemez ve kaldırmaz. Hesaplar bağlı kalır ve var olan kayıtlar çalışmaya devam eder.

```sh
sudo -u openrunner openrunner set github_app_sync false
```

Değişiklik yeniden başlatma gerektirmez. Ayrıntılar: [Yapılandırma](configuration.tr.md#genel-ayarlar).

## Sunucunun Sakladıkları

| Dosya                                      | İçerik                                                 |
|--------------------------------------------|--------------------------------------------------------|
| `<data_dir>/github-app.json`               | İlk App'in kimliği ve özel anahtarı (`0600` izniyle)   |
| `<data_dir>/github-app-registrations.json` | Sunucunun onun için eklediği kayıtlar (`0600` izniyle) |
| `<data_dir>/github-apps/`                  | Diğer her hesap için aynı iki dosya                    |

Özel anahtarlar sunucuda durur. Sunucu bu anahtarlarla, seçtiğiniz repolara self-hosted runner ekleyebilir ve bunları kaldırabilir. Seçmediğiniz bir repoda hiçbir şey yapamaz. App'in bu repolarda "Administration: read and write" izni vardır, çünkü GitHub bir runner kaydetmek için bu izni ister. `<data_dir>` dizinini yalnızca servis hesabının okuyabileceği biçimde tutun.

Erişimi geri almak için hesabı sunucudan çıkarın ve App'ini GitHub'da silin.

## Bir Sorun Olduğunda

- **Repolar okunamadı**: Servis log'una `The repositories of the GitHub App were not read` satırı nedeniyle birlikte yazılır. Her neden bir kez yazılır. Birden fazla hesap varsa satırda hesabın adı da yazar. **Hesaplar** sayfası ve [`openrunner status`](cli.tr.md#openrunner-status) son okumayı gösterir. Başarısız bir okuma hiçbir kaydı değiştirmez.
- **Kayıt eklenmiyor**: Servis, sunucudaki kayıtlardan birini okuyamadığında App için kayıt eklemez. Kaldırılmış bir kaydın dizininde başka dosyalar kaldığında da eklemez. Servis log'unda o kaydın adı yazar. Kaydı onarın veya silin, sonraki okuma kaldığı yerden devam eder.
- **Ad GitHub'da kullanılıyor**: Reponun başka bir runner'ı `<sunucu>-<repo>` adını taşıyorsa sunucu kayıt eklemez ve nedeni servis log'una bir kez yazar. O runner'ı GitHub'da kaldırın veya kaydı başka bir adla kendiniz ekleyin.
- **Bir işlem sürüyor**: Servis App için kayıt eklerken veya kaldırırken web arayüzü ve MCP başka bir işlem başlatmaz. Birkaç saniye sonra yeniden deneyin.