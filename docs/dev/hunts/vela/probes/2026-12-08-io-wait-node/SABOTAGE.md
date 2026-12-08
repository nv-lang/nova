# Саботажники проб `2026-12-08-io-wait-node`

Каждый саботажник — одно сломанное условие нового механизма. Правка вносится
в файл рантайма, дерево собирается заново (`target/.nova-cache` удалён), проба
должна покраснеть; правка откатывается — проба зеленеет. Числа — в отчёте
[`2026-12-08-io-wait-node.md`](../../2026-12-08-io-wait-node.md).

Все правки ниже — точечные замены строк; путь `RT` —
`compiler-codegen/nova_rt`.

| Имя | Файл | Что ломается | Ждём красной |
|---|---|---|---|
| S1 | `RT/driver.c` | сигнал не отправляется: в `nova_driver_submit_job` строка `if (wake) _nova_driver_wake();` заменена на пустую | `driver-wake-signal` |
| S3 | `RT/driver.c` | счётчик не возвращён: в `_nova_driver_take_jobs` строка `_nova_driver_inflight -= taken;` заменена на `(void)taken;` | `driver-wake-signal` |
| S4 | `RT/driver.c` | драйвер не объявляет сон: в `_nova_driver_take_jobs` удалён store `_nova_driver_asleep = 1` | `driver-wake-signal` |
| S2a | `RT/channels.h` | будящий не будит: оба вызова `nova_goready(w->co)` в `_nova_channel_wake_recv_with_value` и `_nova_channel_wake_send` заменены на пустые | `chan-wait-node` |
| S2b | `RT/channels.h` | узел не будит: в `nova_wait_wake` вызов `nova_goready(co)` заменён на `return 1;` | `tcp-wait-node`, `fs-wait-node`, `process-wait-node` (каналы должны остаться зелёными: они узлом `NovaWaitNode` не пользуются) |

Порядок одного прогона:

```sh
export NOVA_REPO_ROOT=<корень>
cp compiler-codegen/nova_rt/{net.c,process.c,driver.c,fs.c,channels.h} <скретч>/pristine/
# внести правку S<n>
rm -rf target/.nova-cache
bash docs/dev/hunts/vela/probes/2026-12-08-io-wait-node/<проба>/cmd.sh   # красная
cp <скретч>/pristine/* compiler-codegen/nova_rt/
rm -rf target/.nova-cache
bash docs/dev/hunts/vela/probes/2026-12-08-io-wait-node/<проба>/cmd.sh   # зелёная
```

Что саботажниками НЕ покрыто и почему:

- замена собственного пинка драйвера (self-directed `uv_async_send` после
  обработки партии, страховка №2046) на неперекрывающую итерацию
  `UV_RUN_NOWAIT`: носитель №2046 — редкое эмпирическое окно, которое
  саботажем не открывается; эквивалентность показана только по строкам;
- путь PTY на Windows (`_pty_notify_wake` в `process.c`): платформы нет.
