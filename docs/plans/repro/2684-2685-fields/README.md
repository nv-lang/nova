# №2684 и №2685. Проверка пропускает ошибку до сборки

Windows, release 282070aa5f8be29945d0be13f62d7a721464bd97 без D525, Clang. SHA-256 nova.exe 327704F7083F33E46AC9FE73B43C71DD16E68DE162B9BE3F8F8A4DD8B573E7FB. Также воспроизводится на e5df11dd0 с D525. Каждый пример отдельно положить в src/kanban_min.nv пакета kanban_min. Выполнить `nova check src/kanban_min.nv` и `nova build --toolchain clang src/kanban_min.nv -o probe`. В обоих случаях коды возврата 0 и 1. Исполняемый файл для ошибочных входов не получен.

## 2684

`for-in: cannot resolve iterator type for expression of C-type ''.`

№1501 и №1950 про допустимые массивы, здесь нет итерируемого значения. При проверке заменить fields в объявлении и литерале на title, оставив Task.fields в цикле. Снова check 0. Принятие будущей формы метаданных потребует отдельного отрицательного контроля с заведомо неверным именем. Положительный контроль на базе — добавить `fn fields(t Task) -> []int => [t.fields]` и выполнить `for f in fields(task) { println(f) }`. Проверка и сборка проходят, вывод 7.

## 2685

Clang на выражении `(task)[f]` сообщает `error: operand of type 'Nova_Task' (aka 'struct Nova_Task') where arithmetic or pointer type is required`. Это обычный индекс int. Никаких дескрипторов нет. Положительный контроль — после объявления f записать `ro xs = [task]`, затем `println(xs[f].fields)`. Проверка и сборка проходят, вывод 7.
