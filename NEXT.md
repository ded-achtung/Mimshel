# NEXT — ближайшие шаги

Updated on 2026-12-28.

The current milestone is `v0.0.9-alpha` on `master`.
**Название проекта:** Mimshel (Мимшел); команда `mimshel` (прежняя `shell` — ссылка).

Этот файл — живой список следующей работы. Пункты здесь не означают, что они уже реализованы или подтверждены тестированием.

## 1. Первые три пользовательских теста — до фиксации границ проекта

**Не создавать и не утверждать `SCOPE` / `NON-GOALS` заранее.** Их содержание должно следовать из реальных вопросов, действий и затруднений трёх людей, а не из гипотез автора.

- [ ] **Тест 1:** человек пробует альфа-сборку; записать дословные вопросы, ожидаемое поведение, конкретные препятствия, дистрибутив, разрешение и версию программы.
- [ ] **Тест 2:** другой человек пробует прототип; зафиксировать вопросы и реальные результаты, не подсказывая заранее «правильные» сценарии.
- [ ] **Тест 3:** третий независимый тест; собрать неожиданные вопросы и повторяющиеся проблемы.
- [ ] После третьего теста сгруппировать наблюдения и сослаться на три записи испытаний.
- [ ] **Только после этого** составить `SCOPE.md` и `NON-GOALS.md`, отделив подтверждённые запросы от предположений и обозначив спорные решения.

Шаблон записи одного теста: дата, условия и версия, что человек пытался сделать, его дословный вопрос, что произошло, что он ожидал, насколько проблема воспроизводима. **Автоматические тесты Cargo/CI не считаются этими тремя пользовательскими тестами.**

## 2. Надёжность перед следующей альфой

- [ ] Проверить на реальном Linux массовое копирование, перемещение между разными дисками и конфликты имён.
- [ ] Заменить уязвимые проверки `cp/mv --no-clobber` атомарными операциями там, где это технически возможно; отдельно обработать другие файловые системы и частичные сбои.
- [ ] Испытать восстановление из резервной копии и откат на Xfce после ошибки установки.
- [ ] Провести ручной аудит поведения блокировщика при сбое, смене экрана и разблокировке.

## 3. Отрисовка и производительность

- [ ] Замерить на реальном оборудовании старт, RSS/PSS, загрузку и пробуждения CPU в простое, время полного и частичного кадра.
- [ ] Сравнить до/после на одинаковом наборе файлов: 100, 500 и 1000 значков; отдельно оценить перемещение группы.
- [ ] Проверить частичную перерисовку на перекрытиях и при смене масштаба; исправить обнаруженные артефакты.
- [ ] Проверить кэш PNG на популярных темах значков, включая наследование и повторную генерацию.

## 4. Мониторы и UX

- [ ] Протестировать RandR на двух мониторах, разных масштабах, отрицательных координатах и при горячем отключении.
- [ ] Определить поведение значков на всех экранах **по итогам первых трёх пользовательских тестов**; пока интерфейс размещает их на первом мониторе.
- [ ] Проверить переполнение сетки значков на небольшом экране и сформулировать решение после наблюдений пользователей.

## 5. Имя проекта

- [x] Выбрано название **Mimshel (Мимшел)**: связь с Мимасом, кратером Гершель и графической оболочкой (*shell*).
- [ ] Проверить название в официальных реестрах товарных знаков до использования в коммерческом продукте; предварительный поиск не является юридическим заключением.
- [x] Переименованы команда (`mimshel`), настройки, пути и системные интеграции с переносом прежних имён (25.10.2026). Проверить переход на ноутбуке: `./install.sh` или `mimshel apply` и перезаход в сеанс.

## 6. Процесс выпуска

- [ ] Проверить `v0.0.1-alpha` на физической машине и сохранить протокол результатов.
- [ ] Перед любым следующим тегом обновить `CHANGELOG.md` и этот файл.
- [x] Экспериментальная ветка перенесена в `master` 25.10.2026 — решение пользователя, CI зелёный.
- [ ] После трёх пользовательских тестов пересмотреть приоритеты и документировать границы проекта.

**Note:** since v0.0.2-alpha the Cargo workspace version matches the release tag (`0.0.2-alpha`; `mimshel --version`). Tag `v0.0.1-alpha` predates that and the code there says `0.1.0`.

**Roadmap review (2026-10-25):** what to do, postpone or drop after the audit — see `docs/roadmap-review.md`.

**Wayland (2026-10-26):** own compositor on Smithay — decision, phases and the X11→Wayland mapping in `docs/wayland-plan.md`.

**Wayland postponed (2026-10-26):** finish the X11 project first; phase 0 results are kept in `docs/wayland-plan.md`.

**v0.0.4-alpha (2026-10-29):** UI languages from the outside PR #4 by ra1nzzz (en/ru/zh/zh_TW, English default, hot reload of everything incl. the clock); menu bar icons into the Control Center; the dock waits for new windows to draw.

**v0.0.5-alpha (2026-10-29):** own System Settings window (with Displays and Keyboard pages), the copy window, the terminal and Dock made lighter, folder windows answering clicks again (a 0.0.4 bug), one lock screen before sleep.

**v0.0.6-alpha (2026-10-31):** unmounted external disks in Devices with a read-only fallback and notifications (an NTFS disk Windows did not close); Alt left to programs (xfwm4 easy_click → Super); Houdini maximizes (borderless_maximize off).

**v0.0.7-alpha (2026-12-03)** adds the folder list view, refreshes the desktop during long file operations and avoids a home-directory scan at startup. The laptop checks covered X11 file updates and startup with 1,000 home-directory entries.

**v0.0.8-alpha (2026-12-13)** brings trackpad gestures, a window overview, workspace switching, tabbed folders and redesigned settings to X11. The laptop checks covered returning to the desktop from Apps with a trackpad swipe.

**v0.0.9-alpha (2026-12-28)** adds screenshots, live wallpapers, per-app swipe bindings and batch renaming. The dock supports scrolling and keyboard navigation. The nested compositor now restores maximized windows after fullscreen and keeps panels clear of fullscreen clients.

**Wayland phase 1 started (2026-10-31):** the platform boundary — `crates/platform`, the door `apps/mimshel/src/platform.rs`, parts moved one at a time (`docs/platform.md`; the copy window first, the rest by Codex).
