# Проверка пробуждения драйвера на Windows

Из корня отдельной копии на Windows 10 1803 или новее в Developer
PowerShell с Clang и CMake. Используется тот же libuv, что и у Nova.

```powershell
$uv = 'compiler-codegen/nova_rt/libuv'
$probe = 'spec_tests/conformance/standalone/windows_driver_poll_timer/probe.c'
$build = 'target/windows-driver-poll-timer'
cmake -S $uv -B $build -DBUILD_TESTING=OFF -DLIBUV_BUILD_SHARED=OFF
cmake --build $build --config Release --target uv_a
$archive = (Get-ChildItem $build -Recurse -Filter libuv.lib | Select-Object -First 1).FullName
if (!$archive) { throw 'libuv.lib not found' }
$libs = @($archive, 'advapi32.lib', 'iphlpapi.lib', 'psapi.lib', 'shell32.lib',
          'user32.lib', 'userenv.lib', 'ws2_32.lib', 'dbghelp.lib', 'ole32.lib')
foreach ($variant in 'native', 'NO_HIGHRES', 'ARM_FAILURE') {
    $define = @()
    if ($variant -ne 'native') { $define = @("/DNOVA_PROBE_$variant") }
    $exe = "$build/probe-$variant.exe"
    clang-cl /nologo "/I$uv/include" @define "/Fo$build/" "/Fe$exe" $probe /link @libs
    if ($LASTEXITCODE) { throw "Probe build failed ($variant)" }
    $process = Start-Process -FilePath $exe -NoNewWindow -PassThru
    if (!$process.WaitForExit(30000)) {
        Stop-Process -Id $process.Id -ErrorAction SilentlyContinue
        throw "Probe timed out ($variant)"
    }
    if ($process.ExitCode) { throw "Probe failed ($variant)" }
}
```

Запускать пробу с внешним лимитом процесса 30 с. Она проверяет сигнал,
перевзвод в обе стороны, отмену и закрытие с взведённым таймером.
Два варианта с инъекцией отказа проверяют переход на штатный poll при
отказе создания и при отказе вооружения. Лимиты этой пробы служат
ограничителями зависаний и не измеряют выигрыш по латентности.

**Контроль мутации.** В отдельной копии заменить `timer->wake();` в
`driver_win_timer.h` на `(void)timer;` и повторить вариант `native`.
Он должен выйти с кодом 1 и `The poll timer did not publish a wake`.
Восстановить строку и получить `driver poll timer ok` во всех трёх вариантах.

**Интеграция.** Указать `NOVA_RT_DIR`, `NOVA_STD_PATH` и `NOVA_CG_INCLUDE`
из проверяемой копии. Запустить `nova test` с явными путями к
`handler_tls_after_migration.nv`, `d316_sleep_minimum.nv`,
`driver_sleep_door.nv`, `cancel_sleep_child_body_exits.nv` и
`runtime_exit_live_sleeping_child.nv` из `spec_tests/conformance/standalone`.
Для Dev и Release использовать `--full --toolchain clang --jobs 1`.
Режим с четырьмя воркерами задан маркером самой TLS-фикстуры.
Проверить также прямые запуски на исходной базе и на кандидате с теми же
флагами и нагрузкой, с трассой arm → IOCP → callback → ready → resume.
Оценивать выигрыш по измеренной задержке ожидания IOCP и сохранять
штатные проверки миграции, нижней границы сна и отмены.
