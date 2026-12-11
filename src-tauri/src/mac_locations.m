#import <AppKit/AppKit.h>
#import <sqlite3.h>
#import <CoreServices/CoreServices.h>
#import <SystemConfiguration/SystemConfiguration.h>

static char *json(id obj) {
    NSData *data = [NSJSONSerialization dataWithJSONObject:obj options:0 error:NULL];
    return data ? strdup([[[NSString alloc] initWithData:data encoding:NSUTF8StringEncoding] UTF8String]) : NULL;
}

char *fp_volume(const char *path, bool *ejectable) {
    @autoreleasepool {
        NSURL *url = [NSURL fileURLWithPath:@(path)];
        NSDictionary *values = [url resourceValuesForKeys:@[NSURLVolumeLocalizedNameKey, NSURLVolumeIsEjectableKey] error:NULL];
        *ejectable = [values[NSURLVolumeIsEjectableKey] boolValue];
        NSString *name = values[NSURLVolumeLocalizedNameKey];
        return name.length ? strdup(name.UTF8String) : NULL;
    }
}

char *fp_computer(void) {
    @autoreleasepool {
        NSString *name = CFBridgingRelease(SCDynamicStoreCopyComputerName(NULL, NULL));
        return name.length ? strdup(name.UTF8String) : NULL;
    }
}

char *fp_tag_catalog(void) {
    @autoreleasepool {
        NSMutableDictionary *tags = [NSMutableDictionary dictionary];
        NSArray *labels = NSWorkspace.sharedWorkspace.fileLabels;
        for (NSUInteger i = 1; i < MIN(labels.count, 8); i++) {
            if ([labels[i] length]) tags[labels[i]] = @(i);
        }
        NSArray *favorites = [[NSUserDefaults.standardUserDefaults persistentDomainForName:@"com.apple.finder"] objectForKey:@"FavoriteTagNames"];
        for (NSString *name in favorites) if (name.length && !tags[name]) tags[name] = @0;
        NSString *prefs = [NSHomeDirectory() stringByAppendingPathComponent:@"Library/SyncedPreferences"];
        NSDictionary *legacy = [NSDictionary dictionaryWithContentsOfFile:[prefs stringByAppendingPathComponent:@"com.apple.finder.plist"]];
        NSArray *registered = [legacy valueForKeyPath:@"values.FinderTagDict.value.FinderTags"];
        NSString *dbPath = [prefs stringByAppendingPathComponent:@"com.apple.kvs/com.apple.KeyValueService-Production.sqlite"];
        sqlite3 *db = NULL;
        if (sqlite3_open_v2(dbPath.fileSystemRepresentation, &db, SQLITE_OPEN_READONLY, NULL) == SQLITE_OK) {
            sqlite3_stmt *stmt = NULL;
            if (sqlite3_prepare_v2(db, "SELECT ZPLISTDATAVALUE FROM ZSYDMANAGEDKEYVALUE WHERE ZKEY='FinderTagDict'", -1, &stmt, NULL) == SQLITE_OK && sqlite3_step(stmt) == SQLITE_ROW) {
                NSData *data = [NSData dataWithBytes:sqlite3_column_blob(stmt,0) length:sqlite3_column_bytes(stmt,0)];
                id plist = [NSPropertyListSerialization propertyListWithData:data options:0 format:NULL error:NULL];
                if ([plist isKindOfClass:NSDictionary.class] && [plist[@"FinderTags"] isKindOfClass:NSArray.class]) registered = plist[@"FinderTags"];
            }
            sqlite3_finalize(stmt);
        }
        sqlite3_close(db);
        for (NSDictionary *tag in registered) {
            if ([tag isKindOfClass:NSDictionary.class] && [tag[@"n"] isKindOfClass:NSString.class]) tags[tag[@"n"]] = @([tag[@"l"] unsignedIntegerValue] % 8);
        }
        NSString *key = @"kMDItemUserTags";
        MDQueryRef query = MDQueryCreate(NULL, CFSTR("kMDItemUserTags == '*'"), (__bridge CFArrayRef)@[key], NULL);
        if (query) {
            if (MDQueryExecute(query, kMDQuerySynchronous)) {
                NSArray *values = CFBridgingRelease(MDQueryCopyValuesOfAttribute(query, (__bridge CFStringRef)key));
                for (id value in values) {
                    NSArray *names = [value isKindOfClass:NSArray.class] ? value : @[value];
                    for (id name in names)
                        if ([name isKindOfClass:NSString.class] && [name length] && !tags[name]) tags[name] = @0;
                }
            }
            CFRelease(query);
        }
        return json(tags);
    }
}
