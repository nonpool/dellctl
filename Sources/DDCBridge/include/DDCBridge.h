#ifndef DDC_BRIDGE_H
#define DDC_BRIDGE_H
#include <stdint.h>
#include <stddef.h>
typedef struct {
    void *service;
    uint64_t registry_id;
    uint8_t edid[256];
    size_t edid_length;
} DDCDevice;
int ddc_enumerate(DDCDevice *devices, int capacity);
void ddc_close(void *service);
int32_t ddc_write(void *service, const uint8_t *bytes, uint32_t length);
int32_t ddc_read(void *service, uint8_t *bytes, uint32_t length);
#endif
