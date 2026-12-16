/* The Mach types and the one call the extracted functions make, replaced
 * by a table of map entries: [lo, hi), readable or not. */
#include <stdint.h>
#include <stdbool.h>
#include <stdio.h>
#include <string.h>
typedef uint64_t mach_vm_address_t; typedef uint64_t mach_vm_size_t;
typedef int kern_return_t; typedef unsigned int mach_msg_type_number_t;
typedef int vm_region_flavor_t; typedef int mach_port_t; typedef void* vm_region_info_t;
#define KERN_SUCCESS 0
#define MACH_PORT_NULL 0
#define VM_PROT_READ 1
#define VM_REGION_BASIC_INFO_64 9
#define VM_REGION_BASIC_INFO_COUNT_64 9
typedef struct { int protection; } vm_region_basic_info_data_64_t;
struct E { uintptr_t lo, hi; bool readable; };
static struct E map[128]; static int nentries;
static kern_return_t mach_vm_region(int t, mach_vm_address_t* a, mach_vm_size_t* s, vm_region_flavor_t f, vm_region_info_t i, mach_msg_type_number_t* c, mach_port_t* o) {
    (void)t; (void)f; (void)c; *o = 0;
    for (int k = 0; k < nentries; k++) {
        if (map[k].hi > *a) {           /* the entry at or above the address */
            *a = map[k].lo; *s = map[k].hi - map[k].lo;
            ((vm_region_basic_info_data_64_t*)i)->protection = map[k].readable ? VM_PROT_READ : 0;
            return map[k].hi > map[k].lo ? KERN_SUCCESS : 1;
        }
    }
    return 1;                            /* nothing at or above: a hole to the end */
}
static mach_port_t mach_task_self(void) { return 0; }
static void mach_port_deallocate(int t, mach_port_t p) { (void)t; (void)p; }
