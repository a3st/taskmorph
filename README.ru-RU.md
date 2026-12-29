<p align="center"><img src="public/mark.svg" alt="TaskMorph" width="72"></p>

<h1 align="center">TaskMorph</h1>

<p align="center">
  Настраиваемая панель задач для Windows 11<br>
  <strong>0.9.0 · Windows 11 x64 · Rust</strong>
</p>

<p align="center">
  <a href="README.md">English</a> · <strong>Русский</strong>
</p>

TaskMorph скрывает панель Explorer на время работы. На панели доступны «Пуск», закреплённые и открытые приложения, системный трей, переключатель языка и часы.

## Раскладки

| Режим | Расположение |
| --- | --- |
| Compact | Виджет, приложения и трей на одном острове по центру. |
| Split | Виджет, приложения и трей расположены отдельно. |
| Full width | Панель занимает ширину экрана с учётом боковых отступов. |

## Запуск

Поместите три файла одной версии в папку с правом записи.

- **taskmorph-shell.exe** запускает панель.
- **taskmorph-guard.exe** автоматически запускается вместе с Shell и следит за завершением процесса, чтобы вернуть панель Windows.
- **taskmorph-config.exe** открывает настройки внешнего вида и автозапуска.

Откройте PowerShell в этой папке. Выполняйте команды по отдельности.

```powershell
# Запустить панель
.\taskmorph-shell.exe

# Открыть настройки
.\taskmorph-shell.exe --settings

# Завершить Shell и вернуть панель Windows
.\taskmorph-shell.exe --exit
```

## Настройки

Нажмите **Применить**, чтобы сохранить `config.json` рядом с EXE и обновить панели на всех мониторах. Если Shell закрыт, настройки загрузятся при следующем запуске. Закрытие редактора отменяет несохранённые изменения.

Для одного острова выберите `mode` = `content_fit` и `content_fit.layout` = `compact`. В [файле по умолчанию](crates/common/src/default_config.json) указаны диапазоны размеров, цвета, прозрачность и параметры рамки. Допускаются комментарии и завершающие запятые.

После ручной правки перечитайте файл в редакторе и нажмите **Применить**. При сбросе с последующим применением предыдущая версия сохраняется в `config.old.json`.

## Сборка из исходников

Нужны Git, Rust stable для MSVC x64, Visual Studio Build Tools с C++ и Windows SDK. Из корня репозитория выполните

```powershell
cargo test --workspace --locked
cargo build --workspace --release --locked
.\target\release\taskmorph-shell.exe
```

Все три программы собираются в `target/release/`.

[Shell + Guard](crates/shell/) · [Настройки](crates/config/) · [Общие типы и конфигурация](crates/common/) · [GitLab Pages](public/index.html)
