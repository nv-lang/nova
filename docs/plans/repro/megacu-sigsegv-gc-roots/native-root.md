## Узкая проверка потери корня на стеке Windows

Исходник проверки — `docs/plans/repro/megacu-native-root.c.txt`. Единственная живая ссылка остаётся у зарегистрированного потока, который ждёт события и ещё не создавал арену. Основной поток пять раз запускает сборку и финализаторы при включённом incremental GC. Контроль после выхода потока проверяет, что финализатор вообще может сработать.

Из корня чистого дерева выполните в PowerShell. Задайте `$scratch` (существующий scratchpad), `$gcInc` (каталог с gc.h), `$gcLib`, `$uvLib`, `$rtLib` (полные пути к соответствующим библиотекам этой сборки) и `$cc` (путь к clang.exe).

```powershell
$rt = (Resolve-Path compiler-codegen/nova_rt).Path
$source = Get-Content "$rt/fiber_arena_win.c" -Raw
$line = 'if (_nova_fw_prev_push_other_roots) _nova_fw_prev_push_other_roots();'
if ($source.Split($line, [StringSplitOptions]::None).Length -ne 2) { throw 'Unexpected callback source' }
foreach ($variant in 'without','with') {
    $body = if ($variant -eq 'without') { $source.Replace($line,'') } else { $source }
    $obj = "$scratch/$variant.obj"
    $exe = "$scratch/$variant.exe"
    $body | & $cc -x c - -c -O2 -DNOVA_GC_BOEHM -DGC_THREADS -iquote $rt -I $gcInc -o $obj
    if ($LASTEXITCODE) { throw 'Arena compilation failed' }
    & $cc -O2 -I $gcInc -x c docs/plans/repro/megacu-native-root.c.txt -x none $obj $rtLib $gcLib $uvLib -lws2_32 -luserenv -liphlpapi -lpsapi -ladvapi32 -ldbghelp -luser32 -lole32 -o $exe
    if ($LASTEXITCODE) { throw 'Harness link failed' }
    foreach ($i in 1..5) {
        & $exe
        $expected = if ($variant -eq 'without') { 1 } else { 0 }
        if ($LASTEXITCODE -ne $expected) { throw "Unexpected result: $variant run $i" }
    }
}
```

Наблюдение для механизма потери корня: без вызова предшественника 5/5 раз `while_held=1 after_exit=1`; с вызовом 5/5 раз `while_held=0 after_exit=1`. Исторический SIGSEGV слитого CU в этом тесте непосредственно не вызывается.
