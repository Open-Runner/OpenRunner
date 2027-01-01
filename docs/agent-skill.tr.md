# Yapay Zekâ Agent'ları için Skill

OpenRunner skill'i, bir repository'nin GitHub Actions job'larını yapay zekâ agent'ınızın OpenRunner sunucunuza taşımasını sağlar. Workflow dosyalarını, runner label'larını veya Docker'ı bilmeniz gerekmez: agent projenizi okur, ne bulduğunu anlatır, seçimlerinizi sorar ve değişiklikleri yapar.

## Başlamadan Önce

- **OpenRunner bir sunucuda veya bilgisayarınızda kurulu olmalıdır.** Skill onu kurmaz. Kurulumu [Hızlı Başlangıç](getting-started.tr.md) anlatır.
- **Repository bilgisayarınızda olmalı** ve içinde en az bir workflow dosyası bulunmalıdır.
- **GitHub CLI (`gh`) ile giriş yapılmış olmalıdır.** `gh auth status` durumu gösterir, `gh auth login` giriş yapar. [Gitea veya Forgejo](gitea.tr.md) sunucusundaki bir repository için `gh` gerekmez; agent, token'ı konuşmada göstermeden nasıl vereceğinizi anlatır.

## Skill'i Kurun

Agent'ınızı seçin. Skill bir kez kurulur ve bütün projelerinizde çalışır.

=== "Claude Code"

    Bunu Claude Code'un içine yazın:

    ```text
    /plugin install openrunner --marketplace Open-Runner/OpenRunner
    ```

    Yeni sürümlerin kendiliğinden gelmesi için `/plugin` ekranını açın, **Marketplaces** altında `openrunner` seçeneğine girin ve auto-update'i bir kez açın.

=== "Codex"

    Bunları terminalde çalıştırın:

    ```sh
    codex plugin marketplace add Open-Runner/OpenRunner
    codex plugin add openrunner@openrunner
    ```

    Yeni sürümler kendiliğinden gelir.

=== "OpenCode"

    Bunu terminalde çalıştırın:

    ```sh
    opencode plugin add 'github:Open-Runner/OpenRunner#main::path:plugins/openrunner'
    ```

    Yeni sürümler kendiliğinden gelir.

=== "Copilot CLI"

    Bunları terminalde çalıştırın:

    ```sh
    copilot plugin marketplace add Open-Runner/OpenRunner
    copilot plugin install openrunner@openrunner
    ```

    Yeni sürümü almak için:

    ```sh
    copilot plugin update openrunner
    ```

=== "Devin"

    Bunu terminalde çalıştırın:

    ```sh
    devin plugins install 'Open-Runner/OpenRunner#plugins/openrunner'
    ```

    Yeni sürümü almak için:

    ```sh
    devin plugins update openrunner
    ```

=== "Antigravity"

    Bunu terminalde çalıştırın:

    ```sh
    agy plugin install https://github.com/Open-Runner/OpenRunner/tree/main/plugins/openrunner
    ```

    Yeni sürümü almak için aynı komutu yeniden çalıştırın.

Kurulum sırasında agent açıksa kapatıp yeniden açın.

## Çalıştırın

1. Repository'nizin klasörünü agent'ta açın.
2. Ne istediğinizi kendi cümlenizle, istediğiniz dilde yazın. Örneğin:

    ```text
    Bu repodaki GitHub Actions job'larını OpenRunner sunucuma taşı.
    ```

3. Soruları cevaplayın. Her soruda önerilen seçenek ve bunun projeniz için ne anlama geldiği yazar.

Claude Code'da skill'i `/openrunner:openrunner` yazarak da başlatabilirsiniz.

Hiçbir şey değiştirmeden yalnızca sorabilirsiniz:

```text
Bu repodaki job'lar OpenRunner'da çalışır mı? Bana raporu göster, hiçbir şeyi değiştirme.
```

## Skill Ne Yapar?

1. **Projenizi okur.** Bütün workflow'lara, çağırdıkları script'lere ve testlere bakar, job'larınızın ihtiyaç duyduğu programları listeler.
2. **Runner'ınızı bulur.** Repository'nin hangi runner'ları olduğunu GitHub'a sorar. Hiç yoksa nasıl ekleneceğini gösterir.
3. **İzin verirseniz sunucuyu ölçer.** SSH ile veya kendi bilgisayarınızda sürümü, ayarları ve gereken programlardan hangilerinin kurulu olduğunu okur. Bu adım olmadan da çalışır, o zaman ölçmediği değerleri belirtir.
4. **Rapor gösterir.** Hangi job'ların taşınabileceğini, hangilerinin neden taşınamayacağını, container'da veya doğrudan makinede neyin bozulacağını görürsünüz.
5. **Seçimlerinizi sorar.** Job'ların nerede çalışacağını, aynı anda kaç job çalışacağını ve taşınamayan job'lara ne olacağını siz seçersiniz.
6. **Workflow dosyalarını değiştirir.** `runs-on` değerini değiştirir, raporda yazan sorunları düzeltir, dosyaları denetler ve commit yapar.
7. **Repository'yi sunucuya ekler.** Sunucudaki her değişikliği listeler ve onayınızı bekler. SSH yoksa çalıştıracağınız komutları verir.
8. **Çalıştığını kanıtlar.** Commit'i push eder, böylece gerçek bir çalışma başlar, her job'ı sonuna kadar izler ve sonucu çalışmanın adresiyle birlikte söyler.

## Siz Onaylamadan Ne Yapmaz?

- Değişiklik listesini onaylamadan sunucuda hiçbir şeyi değiştirmez.
- Sunucuyu yalnızca üzerinde job çalışmıyorken yeniden başlatır. Güncel sürümlerde bu iş için yeniden başlatma gerekmez.
- Konuşmada token istemez ve hiçbir token'ı göstermez.
- Sunucunuzun nerede olduğunu tahmin etmez. Siz söylersiniz veya bu bilgiyi vermezsiniz.

## Bir Sorun Olursa

| Gördüğünüz                                | Yapmanız gereken                                                                                                       |
|-------------------------------------------|------------------------------------------------------------------------------------------------------------------------|
| Agent, OpenRunner'ı tanımıyor             | Agent'ı yeniden açın ve skill'in adını verin: "openrunner skill'ini kullan".                                           |
| Repository'nin runner'ı yok               | Onu sunucunuzun [GitHub App'inde](github-app.tr.md) seçin. Sunucu 5 dakika içinde ekler.                               |
| Job bekliyor, başlamıyor                  | `runs-on` değeri runner'ın label'larıyla eşleşmelidir. Agent'a sorun: "Bu job neden bekliyor?"                         |
| Job, eksik bir program yüzünden başarısız | Agent'tan düzeltmesini isteyin. Bir kurulum adımı ekler veya programı içeren bir [job image](job-images.tr.md) önerir. |
| Geri dönmek istiyorsunuz                  | Değişiklik tek bir commit'tir. Agent'tan geri almasını isteyin, job'lar yeniden GitHub'da çalışır.                     |
