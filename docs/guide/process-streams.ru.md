<!-- SPDX-License-Identifier: CC-BY-4.0 -->
# Потоки дочернего процесса (`std.os`)

[English](process-streams.md) | **Русский**

`Command.run()` (D453) запускает программу, ждёт и отдаёт код выхода — больше ничего.
`Command.start()` (план 294, [D492](../../spec/decisions/04-effects.md#d492)) отдаёт **живой
дескриптор** процесса и **байтовые потоки** его stdin, stdout и stderr; эта же страница описывает
остановку такого потомка и всего его дерева и запуск на псевдотерминале. Всё паркует *волокно*,
а не поток ОС; отличия Windows от POSIX перечислены в разделе [Платформы](#платформы).

> `spawn` в Nova — зарезервированное слово (запуск волокна), поэтому метод называется **`start`**.

Примеры, которые можно запустить: [`examples/os/agent_runner.nv`](../../examples/os/agent_runner.nv)
(потоки и временной бюджет), [`examples/os/pty_session.nv`](../../examples/os/pty_session.nv)
(терминал), [`examples/os/proc_no_window.nv`](../../examples/os/proc_no_window.nv) (потомки без
окон).

## Быстрый старт

```nova
import std.io.{IoError, read_to_end, write_all}
import std.os.{Child, ChildStdout, Command, Stdio}

// The running child out of its Result, or fail loudly.
fn started(r Result[Child, IoError]) -> Child {
    match r { Ok(consume c) => c, Err(e) => panic("${e}") }
}

// The child's stdout reader; None would mean stdout was not set to Piped.
fn stdout_of(o Option[ChildStdout]) -> ChildStdout {
    match o { Some(consume s) => s, None => panic("stdout was not piped") }
}

fn run() Proc Io -> Result[(), IoError] {
    consume child = started(Command.new("sort").stdin(Stdio.Piped).stdout(Stdio.Piped).start())
    consume tx = child.take_stdin().unwrap()      // ChildStdin  - io.Write
    consume rx = stdout_of(child.take_stdout())   // ChildStdout - io.Read
    write_all(tx, "b\r\na\r\n".bytes())?  // CRLF works with Windows sort.exe and POSIX sort
    tx.close()                                    // end of input
    ro out = read_to_end(rx)?                     // "a\r\nb\r\n"
    ro status = child.wait()?                     // parks the fiber
    ro text = out.to_str() ?? panic("sort output is not UTF-8")
    print(text.replace("\r\n", "\n"))            // a, then b, each on its own line
    Ok(())
}

fn main() Proc Io -> () {
    match run() { Ok(_) => (), Err(e) => println("${e}") }
}
```

После сортировки программа выводит две строки.

```text
a
b
```

Две небольшие функции-помощника распаковывают `Result` / `Option` для `consume`-привязок.

(`consume child = …` делает выход из области уборкой: ещё живой потомок будет остановлен и убит,
не забранные пайпы закрыты.)

## API

| вызов | что делает |
|---|---|
| `Command.stdin(s)` / `.stdout(s)` / `.stderr(s)` | `Stdio.Null` (умолчание), `Stdio.Inherit`, `Stdio.Piped` |
| `Command.tree(t)` | `Tree.Single` (умолчание) или `Tree.Group`: докуда достают `kill` и отмена |
| `Command.start() Proc -> Result[Child, IoError]` | запустить, не ожидая |
| `Command.output() Proc -> Result[Output, IoError]` | довести до конца и собрать stdout + stderr (`Output { status, stdout, stderr }`) |
| `Child.pid()` | идентификатор процесса ОС |
| `Child.take_stdin()` / `take_stdout()` / `take_stderr()` | `Some(поток)` **один раз**, только если поток был `Piped` |
| `Child.wait()` | дождаться выхода → `ExitStatus` (`code()`, `success()`, `signal()`) |
| `Child.try_wait()` | `Ok(None)` пока идёт, `Ok(Some(status))` после |
| `Child.wait_timeout(d)` | `Ok(None)`, если `d` прошло, а потомок ещё идёт, — никогда не убивает |
| `Child.kill(sig)` | послать `sig`; для уже завершившегося — тоже `Ok` (тогда ничего не посылается) |
| `Child.stop(grace)` | `Terminate`, ожидание до `grace`, затем `Kill` и ожидание выхода |
| `kill_pid(pid, sig, tree)` | тот же сигнал для pid, у которого нет `Child` |
| `ChildStdin.write(data)` | пишет **весь** буфер, `Ok(n)`; мёртвый читатель → `Err(BrokenPipe)` |
| `ChildStdin.close()` | потомок видит конец ввода |
| `ChildStdout.read(buf)` / `ChildStderr.read(buf)` | `Ok(n)` байт, **`Ok(0)` = конец потока** |
| `ChildStdout.close()` | перестать читать; сам процесс не затронут, `wait()` всё равно его ждёт |

Потоки — `io.Read` / `io.Write`, поэтому `read_to_end`, `write_all` и `copy` с ними работают.

## Что стоит знать

* **Давление назад — автоматически.** `read` берёт один кусок и останавливается; очередей внутри
  рантайма нет. Потомок, пишущий быстрее вашего чтения, упирается в пайп ОС (64 КиБ на Linux, пара
  КиБ на Windows): память не растёт, данные не теряются.
* **Правило взаимной блокировки.** Если потомок заполняет stderr, пока вы читаете только stdout,
  оба ждут вечно. Читайте оба из разных волокон, ненужный отправьте в `Stdio.Null` или берите
  `output()` — он вычитывает оба параллельно.
* **Байты, не текст.** Без перекодирования и без перевода строк.
* **Отказы типизированы.** Нет программы → `NotFound`; нельзя запустить → `PermissionDenied`
  (Windows: эквивалент платформы); нет `dir(...)` → `NotFound`/`NotADirectory`; код ОС — в `raw_os`.
  Полная таблица — [Отказы](#отказы).
* **Статус выхода.** Ненулевой код — это `Ok(status)`, не `Err`. Смерть от сигнала POSIX даёт в
  `code()` значение `128 + сигнал`, а в `signal()` — номер (на Windows всегда `None`).
* **Windows: у потомка нет окна.** `Command.run()` и `Command.start()` создают потомка со скрытым
  окном консоли и скрытыми GUI-окнами, независимо от того, есть ли консольная сессия у родителя:
  демон без неё, опрашивающий `git`, не открывает ни одного окна. Потоки потомка это не затрагивает.
  Единственное исключение — поток в `Stdio.Inherit`: потомок пишет в консоль ЭТОГО процесса, и её
  окно родитель показывает или прячет сам. Потомок на PTY (`start_pty`) тоже не затронут: его
  консоль — тот терминал, который вы читаете.

## Остановка потомка, его дерева и ожидание с пределом

* **`kill(sig)` не ждёт.** `wait()` после него отдаёт настоящую причину смерти (`signal() == Some(9)`
  после `Kill` на POSIX), а не `Err`. Убийство уже завершившегося потомка — `Ok`, и ничего не
  посылается: номер его процесса к этому моменту может принадлежать другому.
* **`stop(grace)` — вежливая форма.** Потомок, ушедший по `Terminate`, отдаёт свой статус; не
  послушавший умирает от `Kill`, когда `grace` истёк. На Windows `Terminate` уже заканчивает
  процесс сразу, пауза не тратится.
* **`wait_timeout(d)` никогда не убивает.** `Ok(None)` значит «ещё идёт, решать вам».
* **`Tree.Single` (умолчание) достаёт только до потомка.** Запущенный им внук продолжает жить — и
  держит пайп stdout открытым, поэтому `read_to_end` не вернётся, пока не уйдёт и он.
* **`Tree.Group` достаёт до всего дерева**: потомок возглавляет свою группу процессов (POSIX) или
  Job Object (Windows), и `kill`, `stop`, отмена и уборка бьют по каждому участнику. Дерево не
  переживает лидера: когда лидер вышел — даже сам с кодом 0, — остаток убивается сразу, и пайпы
  доходят до конца. Потомок в `Group` на POSIX теряет управляющий терминал родителя.
* **Выход из области — уборка.** Потомок, ещё живой в момент конца своей области `consume`, получает
  `Terminate`, паузу 500 мс, затем `Kill` (всё дерево при `Tree.Group`), и только после этого блок
  завершается. Не забранные пайпы закрываются.
* **`kill_pid(pid, sig, tree)` — для pid, у которого нет `Child`** (прочитан из файла, сервис
  перезапустился). Лучшее усилие: номер повторно используется после смерти владельца, поэтому,
  пока `Child` у вас, предпочтительнее `Child.kill`. `tree` означает группу с лидером `pid` на POSIX
  и `pid` с потомками на Windows. `pid <= 0` отвергается (`InvalidInput`) — никогда «своя группа»
  и не «все процессы».

```nova
import std.io.{IoError}
import std.os.{Child, Command, Stdio, Tree}
import std.time.duration

fn started(r Result[Child, IoError]) -> Child {
    match r { Ok(consume c) => c, Err(e) => panic("${e}") }
}

fn run() Proc Io -> Result[(), IoError] {
    // A tool that may ignore a polite request: ask, wait 2 s, make it leave - with everything it started.
    consume child = started(Command.new("tool").arg("build").tree(Tree.Group).stdout(Stdio.Null).start())
    ro status = child.stop(2.to_seconds())?
    println("exit ${status.code()}")

    // A budget without a kill: None = the time is up and the child still runs.
    consume other = started(Command.new("tool").arg("probe").start())
    match other.wait_timeout(500.to_millis())? {
        Some(st) => println("finished: ${st.code()}")
        None => println("still running")
    }
    Ok(())
}

fn main() Proc Io -> () {
    match run() { Ok(_) => (), Err(e) => println("${e}") }
}
```

Пример вывода, если первый процесс завершился с кодом 0, а второй через 500 мс ещё работает.

```text
exit 0
still running
```

## Отмена

* **Отменённая область заканчивает само ожидание.** Если `supervised(timeout: …)` / `(cancel: …)`
  отменяется, пока охватывает `wait()`, `Command.run()` или ожидание PTY, рантайм убивает потомка
  (всё дерево при `Tree.Group`), завершает собственную уборку ожидания и останавливает тело
  **на самом ожидании** отменой области: код после ожидания не выполняется — и в теле блока, и в
  волокне `spawn`. Область завершается своим исходом: для `timeout:` это `TimeoutError` (D442).
* **Внутри уборки ожидание сохраняет значение.** Под маской отмены прерванное ожидание отвечает
  `Err(Interrupted)`, уборка выполняется до конца, отмена доставляется после неё.
* **Потомок, вышедший раньше отмены,** отдаёт статус как обычно — `Ok(status)`, и код после
  ожидания выполняется.
* **Отменённые чтение или запись закрывают свой поток.** Каждый следующий вызов отвечает
  `Err(NotConnected)`, поэтому помощники `std.io` возвращаются, а не повторяют вечно.

Что отмена области делает с кодом вокруг ожидания, определяет
[структурная конкурентность](structured-concurrency.ru.md) (D442); эта страница перечисляет
только то, что это значит для дочернего процесса.

## Псевдотерминал (PTY)

Некоторые программы ведут себя иначе, когда «за клавиатурой» никого нет (без цвета, без
приглашений, блочная буферизация). `Command.start_pty(size)` запускает потомка на псевдотерминале
вместо пайпов: один дуплексный байтовый канал — его клавиатура и его экран — и размер окна.

```nova
import std.io.{IoError, write_all}
import std.os.{Command, PtyChild, PtySize}

fn terminal(r Result[PtyChild, IoError]) -> PtyChild {
    match r { Ok(consume p) => p, Err(e) => panic("${e}") }
}

fn run() Proc Io -> Result[(), IoError] {
    consume pty = terminal(Command.new("sh").start_pty(PtySize { rows: 24, cols: 80 }))   // Windows: "cmd"
    write_all(pty, "echo hello\r".bytes())?    // typing; Enter is "\r"
    pty.resize(PtySize { rows: 40, cols: 120 })?
    mut buf []u8 = []u8.new()
    buf.resize(4096, 0 as u8)
    ro n = pty.read(buf)?                      // the screen; Ok(0) = the terminal is gone
    println("${n} bytes of the screen")
    write_all(pty, "exit\r".bytes())?         // let the shell leave
    ro status = pty.wait()?
    println("exit ${status.code()}")
    Ok(())
}

fn main() Proc Io -> () {
    match run() { Ok(_) => (), Err(e) => println("${e}") }
}
```

Пример вывода, если программа прочитала 24 байта и оболочка завершилась с кодом 0.

```text
24 bytes of the screen
exit 0
```

| `PtyChild` | что делает |
|---|---|
| `read(buf)` / `write(data)` / `flush()` | экран / клавиатура (`io.Read` / `io.Write`) |
| `resize(size)` | новый размер окна; потомок его видит (SIGWINCH / событие изменения консоли) |
| `pid()`, `wait()`, `try_wait()` | как у `Child` |
| `kill(sig)` | всё дерево потомка, как `Child` с `Tree.Group` |
| `close()` / выход из scope | повесить трубку, 500 мс, убить дерево, вернуться, когда его нет |

* **Читаются байты терминала, а не потомка.** Набранное отражается эхом; `\n` становится `\r\n`.
  POSIX передаёт вывод потомка через дисциплину терминальной линии. Windows ConPTY рисует вывод
  потомка в экран и отдаёт *его* — та же картинка, не те же байты: `ESC[0m` приходит как `ESC[m`,
  очистка перерисовывает экран, впереди служебный префикс. Сверяйте то, что программа показывает
  (подстроки), а не точные байтовые строки.
* **Enter — `\r`**, как шлёт настоящая клавиатура (ConPTY по `\n` строку не завершает).
* **Ctrl-C** — байт 3: `write([3])`. Потомок получает SIGINT / `CTRL_C_EVENT` (Windows: обычно
  выходит с кодом `0xC000013A`). Потомок на PTY стартует с включённым Ctrl-C, даже если ваш процесс
  его игнорирует.
* **Конец экрана.** `read` отдаёт `Ok(0)` только после последнего байта; на Linux это `EIO` мастера
  после ухода стороны потомка. `resize` после этого — `Err(NotConnected)`.
* **Дерево и терминал не переживают потомка.** Когда он выходит, всё, что он запустил, убивается, а
  `read` после последнего байта отдаёт `Ok(0)`.
* **Настройки `stdin` / `stdout` / `stderr` / `tree` не действуют** для `start_pty`: терминал — все
  три потока сразу, а дерево всегда принадлежит потомку.
* **Одно волокно.** `PtyChild` — одно `consume`-значение: читайте и пишите из одного волокна (набрали —
  прочитали). Разделения на читателя и писателя для двух волокон пока нет.

## Отказы

| ситуация | результат |
|---|---|
| нет такой программы | `Err(NotFound)`, `raw_os` — код ОС |
| программа не исполняема (каталог) | `Err` с кодом ОС: `PermissionDenied` или эквивалент платформы |
| нет `dir(...)` | `Err(NotFound)` или `Err(NotADirectory)` |
| запись в stdin завершившегося потомка | `Err(BrokenPipe)`, без паники |
| потомок убит снаружи, пока вы в `wait()` | `Ok(status)` — не `Err` |
| сигнал, которого у ОС нет (`Signal.Other(999)`) | `Err`: `InvalidInput` на POSIX, `Unsupported` на Windows |
| `kill_pid` несуществующего pid | `Err(NotFound)` |
| `kill_pid` с `pid <= 0` | `Err(InvalidInput)` |
| закрытый поток или операция потока, оборванная отменой | `Err(NotConnected)` — и так на каждый следующий вызов |
| `start_pty` с размером вне 1..32767 | `Err(InvalidInput)` |
| `start_pty` на системе без псевдотерминала | `Err(Unsupported)` |

Для мёртвого потока `Interrupted` не используется намеренно: помощники `std.io` его повторяют, и
закрытый поток отвечал бы одинаково на каждое повторение.

## Платформы

| | POSIX | Windows |
|---|---|---|
| дерево | `setsid`, сигнал всей группе | Job Object; `kill` завершает задание |
| `Interrupt`, `Terminate` | настоящие сигналы | сигналов нет: `Kill` и `Terminate` оба заканчивают процесс сразу; любое другое значение — `Err(Unsupported)`. В PTY Ctrl-C идёт через клавиатуру (`write([3])`) |
| `stop(grace)` | `Terminate`, пауза, `Kill` | `Terminate` окончателен, пауза не тратится |
| смерть от сигнала | `code() == 128 + n`, `signal() == Some(n)` | `signal()` всегда `None`, в том числе после собственного `kill` (`code() == 1`) |
| дерево на Windows | — | внук, рождённый в мгновение между созданием потомка и назначением его в задание, остаётся вне задания; у потомка на PTY такого окна нет |
| PTY | управляющий терминал; байты потомка проходят через дисциплину линии | ConPTY, Windows 10 1809+; вывод — нарисованный экран (см. выше) |
| конец экрана PTY | `EIO` мастера → `Ok(0)` | выходной пайп закрывается при закрытии консоли, что рантайм делает сам при выходе потомка |

**Что где проверено.** Linux: фикстуры `std/src/os/proc_streams`, `std/src/os/proc_control` и
`std/src/os/pty` идут в CI и покрывают всё на этой странице. Windows: те же фикстуры идут в задании
`windows-process-acceptance` (вердикт даёт clang, MSVC информационный); его шаг `std/src/os` пока
разрешено краснеть (`continue-on-error` в файле workflow). macOS: не заявлен — путь PTY там не
проверялся.

## Чего в этой волне нет

`stderr_to_stdout`; разделение `PtyChild` на читателя и писателя; тестовый обработчик `Proc`
(код, запускающий процессы, тестируется на настоящих процессах). macOS не проверялся.

## Как тестировать код, который запускает процессы

`Proc` — plumbing-эффект, как `Os` и `Net`: рабочий код получает `real_proc()` сам
(`#default_handler`). Фикстуры `std/src/os/proc_streams/proc_streams_test.nv` показывают переносимых
потомков-помощников (`sh`/`cat` на POSIX, `powershell` на Windows).
