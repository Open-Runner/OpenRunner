# Kendi makinenizde GitHub Actions

OpenRunner, workflow'larınızdaki job'ları kendi sunucunuzda veya Mac'inizde çalıştırır. Tek servis bütün repository'lerinize yeter.

## Kurun

=== "macOS"

    ```sh
    brew install --cask KilimcininKorOglu/tap/openrunner
    ```

=== "Linux"

    Paketi [son sürümden](https://github.com/Open-Runner/OpenRunner/releases/latest) indirin, ardından dağıtımınıza uygun komutla kurun.

    ```sh
    sudo apt install ./openrunner_<sürüm>_amd64.deb
    sudo dnf install ./openrunner-<sürüm>-1.x86_64.rpm
    ```

=== "Windows"

    Programı ve `install.ps1` dosyasını [son sürümden](https://github.com/Open-Runner/OpenRunner/releases/latest) indirin. Bu komutu yönetici olarak açtığınız PowerShell'de çalıştırın.

    ```powershell
    powershell -ExecutionPolicy Bypass -File .\install.ps1 -Binary .\openrunner-windows-x64.exe -Version <sürüm> -Apply
    ```

## GitHub'a bağlayın

Komutun yazdığı adresi açın ve repository'lerinizi seçin.

=== "macOS"

    ```sh
    openrunner app connect
    ```

=== "Linux"

    ```sh
    sudo -u openrunner openrunner app connect
    ```

=== "Windows"

    ```powershell
    openrunner app connect
    ```

## Workflow'u değiştirin

Workflow bir sonraki çalışmada sizin makinenizde başlar.

```yaml
runs-on: [self-hosted, openrunner]
```

Bu adımı yapay zekâ agent'ınız sizin yerinize yapabilir: [skill'i](agent-skill.tr.md) kurun ve job'larınızı taşımasını isteyin.

## Devam edin

- [Web Arayüzü ve MCP](web-interface.tr.md): job'ları tarayıcıdan izleyin
- [Yapılandırma](configuration.tr.md): sınırları, cache'leri ve proxy'yi ayarlayın
- [Hızlı Başlangıç](getting-started.tr.md): indirilen dosyayı doğrulayın ve token ile kayıt ekleyin
- [Gitea ve Forgejo](gitea.tr.md): bu sunucuların job'larını da çalıştırın
