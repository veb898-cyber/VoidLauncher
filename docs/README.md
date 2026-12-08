# VoidLauncher Documentation

This is the main entry point for VoidLauncher documentation. The repository contains user guides, technical notes, plans and historical implementation material; the categories below separate those purposes.

> Документация проекта разделена на четыре категории: руководство пользователя, техническая документация, дорожные карты и заметки разработки.

## User Guide / Руководство пользователя

Task-oriented instructions for using VoidLauncher. The stable English and Russian guides are complete; Rooms remains a planned experimental page.

| Guide | English | Русский |
|---|---|---|
| Overview | [Overview](user-guide/en/overview.md) | [Обзор](user-guide/ru/overview.md) |
| Installation and first launch | [Installation and first launch](user-guide/en/installation.md) | [Установка и первый запуск](user-guide/ru/installation.md) |
| Instances and mod loaders | [Instances and mod loaders](user-guide/en/instances-and-loaders.md) | [Сборки и загрузчики модов](user-guide/ru/instances-and-loaders.md) |
| Mods, resource packs and shader packs | [Mods, resource packs and shader packs](user-guide/en/mods-resourcepacks-shaders.md) | [Моды, ресурспаки и шейдерпаки](user-guide/ru/mods-resourcepacks-shaders.md) |
| Modpacks | [Modpacks](user-guide/en/modpacks.md) | [Модпаки](user-guide/ru/modpacks.md) |
| Accounts | [Accounts](user-guide/en/accounts.md) | [Аккаунты](user-guide/ru/accounts.md) |
| Verify, repair and backups | [Verify, repair and backups](user-guide/en/verify-repair-backups.md) | [Проверка, восстановление и резервные копии](user-guide/ru/verify-repair-backups.md) |
| Troubleshooting | [Troubleshooting](user-guide/en/troubleshooting.md) | [Решение проблем](user-guide/ru/troubleshooting.md) |
| FAQ | [FAQ](user-guide/en/faq.md) | [Частые вопросы](user-guide/ru/faq.md) |
| User guide index | [User Guide](user-guide/README.md) | [Руководство пользователя](user-guide/README.ru.md) |

## Technical Documentation / Техническая документация

Implementation, verification and architecture notes for developers and maintainers.

- [Compatibility Review E2E](compatibility-review-e2e.md)
- [Fabric Loader integrity model](fabric-loader-integrity.md)
- [Forge and NeoForge integrity model](forge-neoforge-integrity.md)
- [Rooms Tailscale architecture](rooms-tailscale-architecture.md) — architecture of the experimental Rooms feature
- [Known launch-composition issues](../src-tauri/tests/KNOWN_ISSUES.md) — test-level notes, not a user guide

## Roadmaps / Дорожные карты

Plans for future features and project development. These documents describe intentions and research; they do not mean that a feature already exists in the launcher.

- [Roadmaps index](roadmaps/README.md) — skin editor, theme editor and Bedrock integration plans

## Development Notes / Заметки разработки

Internal implementation history, research, design notes and test protocols. These materials are useful for development but are not user instructions and may describe historical or frozen decisions.

- [Liquid Glass design system](liquid-glass-design-system.md) — historical/frozen design reference
- [Liquid Glass research](liquid-glass-research.md)
- [Liquid Glass background lab](liquid-glass-background-lab/README.md)
- [Rooms integration plan](rooms-integration-plan.md) — historical implementation plan
- [Rooms Tailscale report](rooms-tailscale-report.md)
- [Rooms two-machine smoke test](rooms-two-machine-smoke-test.md)
- [Content compatibility implementation plan](superpowers/plans/2026-11-28-content-compatibility-ui.md)
- [Content compatibility design spec](superpowers/specs/2026-11-28-content-compatibility-ui-design.md)

## Project entry points

- [README (English)](../README.md)
- [README (Русский)](../README.ru.md)
- [Contributing](../CONTRIBUTING.md)
- [Security policy](../SECURITY.md)
- [Code of Conduct](../CODE_OF_CONDUCT.md)
- [Third-party notices](../THIRD_PARTY_NOTICES.md)
- [License](../LICENSE)
