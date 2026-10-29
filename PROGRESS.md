# PROGRESS

Цель: полный порт ванильного сервера Minecraft 26.3 (протокол 777) на Rust. Подробности — docs/ARCHITECTURE.md.

## Сделано
- Workspace, xtask (codegen, port-check с несколькими корнями справочника), lux-jcompat, lux-nbt, lux-brigadier.
  Проверено: `cargo test`, `clippy -D warnings`, `fmt --check`, `xtask codegen --check`, `xtask port-check`.
- Репозиторий: github.com/GofMan5/Minecraft-Luxury-core-rust (private), первый коммит запушен.
- Находки ревью базовых крейтов исправлены: NaN в файловом NBT, точный Double/Float.toString
  в lux-jcompat, суррогаты в MUTF-8, wrapping в jcompat, StringTooLong, parse_nodes, итеративная запись NBT.
  Проверено: ревью до «No issues found», сверка с JDK 25 (3,2 млн чисел, 20 тыс. NBT-деревьев, 10 тыс. лимитов).
- lux-core (типы-значения, Component JSON/NBT-кодек на stacker, PalettedContainer): 4 круга ревью исправлены;
  ошибки склеиваются как в DFU («; », последнее поле первым), NaN/Infinity печатаются как в Gson. Сверено с JVM.
- lux-protocol: пакеты M1 по состояниям (`dispatch!`), сетевой NBT, chunk/light/player_info/command tree,
  Encode → Result (EncoderException), частицы, entity data (PARTICLE(S), VILLAGER_DATA, PAINTING_VARIANT,
  RESOLVABLE_PROFILE); отклонения сверены с ARCHITECTURE §10.2.
- Сетевой кодек ItemStack (OPTIONAL/STREAM/OPTIONAL_LIST, DataComponentPatch с простыми компонентами,
  ItemStackTemplate) → container_set_content, container_set_slot, set_equipment, ITEM_STACK, частица `item`.
  Проверено: вердикт OK у ванили на JVM (`regen_vanilla_packets`); остальные компоненты — строка §10.2.

- Сводный круг ревью (lux-core r5 + lux-protocol r2 + ItemStack) закрыт: «No issues found»; закоммичено и запушено.
  Проверено: все пять проверок, нет временных файлов и материалов Mojang.

## Дальше
- Сервер M1: lux-game, lux-server (главный поток со стеком ≥ 8 MiB), luxd, бот lux-client, lux-testkit;
  проверка вживую с ванильным клиентом.
