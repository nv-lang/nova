/* A root cell the collector is told about only by the push_other_roots
 * callback (mode cb) or by GC_add_roots as well (mode reg). argv: cb|reg|none N */
#include <gc.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
typedef struct { long magic; long pad[7]; long link; } Obj;
static Obj* cell_cb;      /* pushed by the callback below, never registered */
static Obj* cell_reg;     /* pushed by the callback AND registered (mode reg) */
static void cb(void) {
    GC_push_all(&cell_cb, (char*)&cell_cb + sizeof cell_cb);
    GC_push_all(&cell_reg, (char*)&cell_reg + sizeof cell_reg);
}
int main(int argc, char** argv) {
    const char* mode = argc > 1 ? argv[1] : "cb";
    int n = argc > 2 ? atoi(argv[2]) : 16;
    GC_set_no_dls(1);
    GC_set_all_interior_pointers(1);
    if (!strcmp(mode, "reg")) GC_add_roots(&cell_reg, (char*)&cell_reg + sizeof cell_reg - 1);
    GC_INIT(); GC_gcollect();
    GC_set_push_other_roots(cb);
    GC_enable_incremental();
    int lost_cb = 0, lost_reg = 0;
    for (int i = 1; i <= n; i++) {
        Obj* a = GC_MALLOC(sizeof(Obj)); a->magic = i; a->link = 0;
        Obj* b = GC_MALLOC(sizeof(Obj)); b->magic = i; b->link = 0;
        cell_cb = a; cell_reg = b;
        /* garbage of the same size, then partial collections */
        for (int j = 0; j < 64; j++) { Obj* g = GC_MALLOC(sizeof(Obj)); g->magic = -1; }
        for (int k = 0; k < 6; k++) GC_collect_a_little();
        if (cell_cb->magic != i) lost_cb++;
        if (cell_reg->magic != i) lost_reg++;
    }
    printf("mode=%s n=%d lost_cb=%d lost_reg=%d\n", mode, n, lost_cb, lost_reg);
    return 0;
}
