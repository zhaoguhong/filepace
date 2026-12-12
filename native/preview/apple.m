// ARC owns all Objective-C objects. Each successful entry point returns one
// retained Core Graphics object. No UI or document is opened by these calls.
#import <AppKit/AppKit.h>
#import <ImageIO/ImageIO.h>
#import <QuickLookThumbnailing/QuickLookThumbnailing.h>
#import <fcntl.h>
#import <unistd.h>

// Seek within a duplicate of the descriptor already checked by Rust.
// This keeps Preview independent of path renames and file size.
static size_t read_at(void *info, void *buffer, off_t pos, size_t count) {
    ssize_t n;
    do {
        n = pread((int)(intptr_t)info - 1, buffer, count, pos);
    } while (n < 0 && errno == EINTR);
    return n > 0 ? (size_t)n : 0;
}

static void close_descriptor(void *info) {
    close((int)(intptr_t)info - 1);
}

CGDataProviderRef fp_provider(int fd, int64_t length) {
    static const CGDataProviderDirectCallbacks callbacks = {
        .version = 0, .getBytesAtPosition = read_at, .releaseInfo = close_descriptor
    };
    int owned = fcntl(fd, F_DUPFD_CLOEXEC, 0);
    if (owned < 0) return NULL;
    CGDataProviderRef result = CGDataProviderCreateDirect(
        (void *)((intptr_t)owned + 1), length, &callbacks);
    if (!result) close(owned);
    return result;
}

CGImageRef fp_image(CGDataProviderRef provider, unsigned width, unsigned height) {
    @autoreleasepool {
        NSDictionary *sourceOptions = @{(id)kCGImageSourceShouldCache: @NO};
        CGImageSourceRef source = CGImageSourceCreateWithDataProvider(
            provider, (__bridge CFDictionaryRef)sourceOptions);
        if (!source) return NULL;
        CGImageRef result = NULL;
        @try {
            if (CGImageSourceGetCount(source) == 0) return NULL;
            NSDictionary *properties = CFBridgingRelease(CGImageSourceCopyPropertiesAtIndex(
                source, 0, (__bridge CFDictionaryRef)sourceOptions));
            NSUInteger w = [properties[(id)kCGImagePropertyPixelWidth] unsignedIntegerValue];
            NSUInteger h = [properties[(id)kCGImagePropertyPixelHeight] unsignedIntegerValue];
            if (!w || !h || w > 16384 || h > 16384 || w * h > 160000000) return NULL;
            NSInteger orientation = [properties[(id)kCGImagePropertyOrientation] integerValue];
            if (orientation >= 5 && orientation <= 8) {
                NSUInteger tmp = w; w = h; h = tmp;
            }
            double scale = MIN(1., MIN((double)width / w, (double)height / h));
            NSUInteger edge = MAX(1, (NSUInteger)ceil(MAX(w, h) * scale));
            NSDictionary *options = @{
                (id)kCGImageSourceCreateThumbnailFromImageAlways: @YES,
                (id)kCGImageSourceCreateThumbnailWithTransform: @YES,
                (id)kCGImageSourceThumbnailMaxPixelSize: @(edge),
                (id)kCGImageSourceShouldCacheImmediately: @YES
            };
            result = CGImageSourceCreateThumbnailAtIndex(source, 0, (__bridge CFDictionaryRef)options);
        } @catch (NSException *e) {
            return NULL;
        } @finally {
            CFRelease(source);
        }
        return result;
    }
}

// NSWorkspace returns the application artwork and any per-file Finder
// customization. Do not mutate the workspace's shared NSImage.
CGImageRef fp_icon(const char *path, unsigned edge) {
    @autoreleasepool {
        @try {
            NSString *name = [[NSFileManager defaultManager]
                stringWithFileSystemRepresentation:path length:strlen(path)];
            if (!name) return NULL;
            NSImage *icon = [NSWorkspace.sharedWorkspace iconForFile:name];
            NSRect rect = NSMakeRect(0, 0, edge, edge);
            CGImageRef cg = [icon CGImageForProposedRect:&rect context:nil hints:nil];
            return cg ? CGImageRetain(cg) : NULL;
        } @catch (NSException *e) {
            return NULL;
        }
    }
}

// Use the system's out-of-process thumbnail providers for selected document
// and movie types. This function only runs on a background worker. A timeout
// cannot leave a late callback holding pointers into the Rust stack.
CGImageRef fp_quick_thumbnail(const char *path, unsigned width, unsigned height, unsigned millis) {
    @autoreleasepool {
        if ([NSThread isMainThread]) return NULL;
        if (@available(macOS 10.15, *)) {
            @try {
                NSURL *url = [NSURL fileURLWithFileSystemRepresentation:path isDirectory:NO relativeToURL:nil];
                if (!url) return NULL;
                QLThumbnailGenerator *generator = QLThumbnailGenerator.sharedGenerator;
                QLThumbnailGenerationRequest *request = [[QLThumbnailGenerationRequest alloc]
                    initWithFileAtURL:url size:CGSizeMake(width, height) scale:1.0
                    representationTypes:QLThumbnailGenerationRequestRepresentationTypeThumbnail];
                dispatch_semaphore_t done = dispatch_semaphore_create(0);
                __block QLThumbnailRepresentation *result;
                [generator generateBestRepresentationForRequest:request completionHandler:
                    ^(QLThumbnailRepresentation *thumbnail, NSError *error) {
                        if (!error) result = thumbnail;
                        dispatch_semaphore_signal(done);
                    }];
                if (dispatch_semaphore_wait(done, dispatch_time(DISPATCH_TIME_NOW,
                        (int64_t)millis * NSEC_PER_MSEC)) != 0) {
                    [generator cancelRequest:request];
                    return NULL;
                }
                if (!result || result.type == QLThumbnailRepresentationTypeIcon) return NULL;
                CGImageRef cg = result.CGImage;
                return cg ? CGImageRetain(cg) : NULL;
            } @catch (NSException *e) {
                return NULL;
            }
        }
        return NULL;
    }
}
