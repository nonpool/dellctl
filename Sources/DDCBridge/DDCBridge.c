#include "DDCBridge.h"
#include <CoreFoundation/CoreFoundation.h>
#include <IOKit/IOKitLib.h>
#include <dlfcn.h>
#include <string.h>

typedef CFTypeRef (*CreateService)(CFAllocatorRef, io_service_t);
typedef IOReturn (*CopyEDID)(CFTypeRef, CFDataRef *);
typedef IOReturn (*I2C)(CFTypeRef, uint32_t, uint32_t, void *, uint32_t);

int ddc_enumerate(DDCDevice *devices, int capacity) {
    CreateService create = (CreateService)dlsym(RTLD_DEFAULT, "IOAVServiceCreateWithService");
    CopyEDID copy = (CopyEDID)dlsym(RTLD_DEFAULT, "IOAVServiceCopyEDID");
    if (!create || !copy) return -1;
    io_iterator_t iterator = 0;
    if (IOServiceGetMatchingServices(kIOMainPortDefault,
        IOServiceMatching("DCPAVServiceProxy"), &iterator) != KERN_SUCCESS) return -2;
    int count = 0;
    io_service_t entry;
    while ((entry = IOIteratorNext(iterator))) {
        CFTypeRef location = IORegistryEntryCreateCFProperty(entry, CFSTR("Location"), NULL, 0);
        int external = location && CFEqual(location, CFSTR("External"));
        if (location) CFRelease(location);
        if (external && count < capacity) {
            CFTypeRef service = create(kCFAllocatorDefault, entry);
            if (service) {
                CFDataRef edid = NULL;
                if (copy(service, &edid) == KERN_SUCCESS && edid) {
                    size_t length = (size_t)CFDataGetLength(edid);
                    if (length >= 128) {
                        DDCDevice *device = &devices[count++];
                        device->service = (void *)service;
                        IORegistryEntryGetRegistryEntryID(entry, &device->registry_id);
                        device->edid_length = length < 256 ? length : 256;
                        memcpy(device->edid, CFDataGetBytePtr(edid), device->edid_length);
                        service = NULL;
                    }
                }
                if (edid) CFRelease(edid);
                if (service) CFRelease(service);
            }
        }
        IOObjectRelease(entry);
    }
    IOObjectRelease(iterator);
    return count;
}
void ddc_close(void *service) { if (service) CFRelease(service); }
int32_t ddc_write(void *service, const uint8_t *bytes, uint32_t length) {
    I2C function = (I2C)dlsym(RTLD_DEFAULT, "IOAVServiceWriteI2C");
    return function ? function(service, 0x37, 0x51, (void *)bytes, length) : kIOReturnUnsupported;
}
int32_t ddc_read(void *service, uint8_t *bytes, uint32_t length) {
    I2C function = (I2C)dlsym(RTLD_DEFAULT, "IOAVServiceReadI2C");
    return function ? function(service, 0x37, 0x51, bytes, length) : kIOReturnUnsupported;
}
