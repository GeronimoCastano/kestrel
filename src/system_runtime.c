/* Format specs, files, processes and clocks (REVIEW2 section 4). */
#include <fcntl.h>
#include <sys/stat.h>
#include <time.h>
#ifndef _WIN32
#include <dirent.h>
#include <sys/wait.h>
#include <unistd.h>
#endif

/* Python's format mini-language: [[fill]align][sign][#][0][width][,|_][.precision][type]. */
typedef struct {
    uint32_t fill;
    char align, sign, group, type;
    bool alternate;
    int64_t width, precision;
} KFormat;

static K_UNUSED KFormat k_format_parse(KString spec) {
    KFormat f = { ' ', 0, '-', 0, 0, false, -1, -1 };
    size_t i = 0;
    if (spec.length) {
        size_t next = 0;
        uint32_t first = k_utf8_next(spec, &next);
        if (next < spec.length && strchr("<>^=", spec.data[next])) {
            f.fill = first;
            f.align = spec.data[next];
            i = next + 1;
        } else if (strchr("<>^=", spec.data[0])) {
            f.align = spec.data[0];
            i = 1;
        }
    }
    if (i < spec.length && strchr("+- ", spec.data[i])) f.sign = spec.data[i++];
    if (i < spec.length && spec.data[i] == '#') { f.alternate = true; ++i; }
    if (i < spec.length && spec.data[i] == '0') {
        if (!f.align) { f.fill = '0'; f.align = '='; }
        ++i;
    }
    if (i < spec.length && spec.data[i] >= '0' && spec.data[i] <= '9') {
        f.width = 0;
        while (i < spec.length && spec.data[i] >= '0' && spec.data[i] <= '9' && f.width < 100000)
            f.width = f.width * 10 + (spec.data[i++] - '0');
    }
    if (i < spec.length && (spec.data[i] == ',' || spec.data[i] == '_')) f.group = spec.data[i++];
    if (i < spec.length && spec.data[i] == '.') {
        ++i;
        f.precision = 0;
        while (i < spec.length && spec.data[i] >= '0' && spec.data[i] <= '9' && f.precision < 100000)
            f.precision = f.precision * 10 + (spec.data[i++] - '0');
    }
    if (i < spec.length) f.type = spec.data[i];
    return f;
}

/* Pads `body` to the width. `prefix` is the sign and base marker, which `=` keeps in front of the fill. */
static K_UNUSED KString k_format_pad(KFormat f, KString prefix, KString body, char default_align) {
    char align = f.align ? f.align : default_align;
    int64_t length = (int64_t)(k_string_scalars(prefix) + k_string_scalars(body));
    int64_t pad = f.width > length ? f.width - length : 0;
    int64_t before = align == '>' || align == '=' ? pad : align == '^' ? pad / 2 : 0;
    int64_t after = pad - before;
    KTextBuilder b = {0};
    if (align == '=') k_text_put_bytes(&b, prefix, 0, prefix.length);
    for (int64_t i = 0; i < before; ++i) k_text_put(&b, f.fill);
    if (align != '=') k_text_put_bytes(&b, prefix, 0, prefix.length);
    k_text_put_bytes(&b, body, 0, body.length);
    for (int64_t i = 0; i < after; ++i) k_text_put(&b, f.fill);
    return k_text_finish(&b);
}

/* Inserts the group separator into the digits before the decimal point. */
static K_UNUSED KString k_format_group(KString digits, char group, size_t every) {
    if (!group) return k_string_copy(digits);
    size_t end = 0;
    while (end < digits.length && digits.data[end] != '.' && digits.data[end] != 'e' && digits.data[end] != 'E') ++end;
    KTextBuilder b = {0};
    for (size_t i = 0; i < end; ++i) {
        if (i > 0 && (end - i) % every == 0) k_text_put(&b, (uint32_t)group);
        k_text_put(&b, (unsigned char)digits.data[i]);
    }
    k_text_put_bytes(&b, digits, end, digits.length);
    return k_text_finish(&b);
}

static K_UNUSED KString k_format_text(KString text, KString spec) {
    KFormat f = k_format_parse(spec);
    KString body = f.precision >= 0 ? k_string_substring(text, 0, f.precision) : k_string_copy(text);
    KString result = k_format_pad(f, k_empty, body, '<');
    k_string_drop(&body);
    return result;
}

static K_UNUSED KString k_format_double(double value, KString spec) {
    KFormat f = k_format_parse(spec);
    bool negative = signbit(value) && !isnan(value);
    double magnitude = fabs(value);
    char type = f.type ? f.type : (f.precision >= 0 ? 'g' : 0);
    KString digits;
    if (type == 0) {
        digits = k_text_double(magnitude);
    } else {
        char format[8];
        int precision = f.precision >= 0 ? (int)f.precision : 6;
        if (type == '%') magnitude *= 100;
        snprintf(format, sizeof format, f.alternate ? "%%#.*%c" : "%%.*%c", type == '%' ? 'f' : type);
        locale_t previous = uselocale(k_number_locale());
        int length = snprintf(NULL, 0, format, precision, magnitude);
        uselocale(previous);
        if (length < 0) k_fatal("double formatting failed");
        digits = k_string_new((size_t)length + (type == '%'));
        previous = uselocale(k_number_locale());
        snprintf(digits.owner->bytes, (size_t)length + 1, format, precision, magnitude);
        uselocale(previous);
        if (type == '%') digits.owner->bytes[length] = '%';
        if (!f.type && f.precision >= 0 && !memchr(digits.data, '.', digits.length)
            && !memchr(digits.data, 'e', digits.length) && isfinite(magnitude)) {
            KString pieces[] = { digits, K_TEXT(".0") };
            KString decimal = k_string_join(2, pieces);
            k_string_drop(&digits);
            digits = decimal;
        }
    }
    KString grouped = k_format_group(digits, f.group, 3);
    k_string_drop(&digits);
    const char *sign = negative ? "-" : f.sign == '+' ? "+" : f.sign == ' ' ? " " : "";
    KString prefix = { sign, strlen(sign), NULL };
    KString result = k_format_pad(f, prefix, grouped, '>');
    k_string_drop(&grouped);
    return result;
}

static K_UNUSED KString k_format_integer(uint64_t magnitude, bool negative, KString spec, KLocation loc) {
    KFormat f = k_format_parse(spec);
    if (f.type && strchr("eEfFgG%", f.type))
        return k_format_double(negative ? -(double)magnitude : (double)magnitude, spec);
    if (f.type == 'c') {
        KString character = k_string_chr(negative || magnitude > UINT64_C(1114111) ? -1 : (int64_t)magnitude, loc);
        KString result = k_format_pad(f, k_empty, character, '<');
        k_string_drop(&character);
        return result;
    }
    unsigned base = f.type == 'x' || f.type == 'X' ? 16 : f.type == 'o' ? 8 : f.type == 'b' ? 2 : 10;
    char buffer[80];
    size_t length = 0;
    const char *alphabet = f.type == 'X' ? "0123456789ABCDEF" : "0123456789abcdef";
    do { buffer[length++] = alphabet[magnitude % base]; magnitude /= base; } while (magnitude);
    for (size_t i = 0; i < length / 2; ++i) { char t = buffer[i]; buffer[i] = buffer[length - 1 - i]; buffer[length - 1 - i] = t; }
    KString digits = k_string_bytes(buffer, length);
    KString grouped = k_format_group(digits, f.group, base == 10 ? 3 : 4);
    k_string_drop(&digits);
    char prefix_text[8] = {0};
    size_t p = 0;
    if (negative) prefix_text[p++] = '-';
    else if (f.sign == '+') prefix_text[p++] = '+';
    else if (f.sign == ' ') prefix_text[p++] = ' ';
    if (f.alternate && base != 10) {
        prefix_text[p++] = '0';
        prefix_text[p++] = base == 16 ? (f.type == 'X' ? 'X' : 'x') : base == 8 ? 'o' : 'b';
    }
    KString prefix = k_string_bytes(prefix_text, p);
    KString result = k_format_pad(f, prefix, grouped, '>');
    k_string_drop(&prefix);
    k_string_drop(&grouped);
    return result;
}
static K_UNUSED KString k_format_int(int64_t value, KString spec, KLocation loc) {
    uint64_t magnitude = value < 0 ? (uint64_t)0 - (uint64_t)value : (uint64_t)value;
    return k_format_integer(magnitude, value < 0, spec, loc);
}
static K_UNUSED KString k_format_nat(uint64_t value, KString spec, KLocation loc) {
    return k_format_integer(value, false, spec, loc);
}

/* assertTrue, assertFalse, assertNotEq and assertNear report the check and what they saw. */
_Noreturn static __attribute__((unused)) void k_check_failed(const char *check, KString detail, KLocation loc) {
    fprintf(stderr, "%s:%zu:%zu: runtime error: %s failed\n  %s\n  ",
            loc.file, loc.line, loc.column, check, loc.expression);
    if (detail.length) fwrite(detail.data, 1, detail.length, stderr);
    fputc('\n', stderr);
    exit(1);
}
/* A failed assertTrue or assertFalse, with `count` pairs of a name and the text of its value. */
_Noreturn static __attribute__((unused)) void k_condition_failed(const char *check, bool condition, size_t count,
                                                                 const KString *values, KLocation loc) {
    enum { LIMIT = 2000 };
    fprintf(stderr, "%s:%zu:%zu: runtime error: %s failed\n  %s\n  the condition was %s\n",
            loc.file, loc.line, loc.column, check, loc.expression, condition ? "true" : "false");
    for (size_t i = 0; i < count; i++) {
        KString name = values[2 * i], value = values[2 * i + 1];
        size_t length = value.length;
        if (length > LIMIT) {
            length = LIMIT;
            while (length > 0 && ((unsigned char)value.data[length] & 0xC0) == 0x80) length--;
        }
        fputs("  ", stderr);
        if (name.length) fwrite(name.data, 1, name.length, stderr);
        fputs(": ", stderr);
        if (length) fwrite(value.data, 1, length, stderr);
        fputs(length < value.length ? "...\n" : "\n", stderr);
    }
    exit(1);
}
static __attribute__((unused)) void k_assert_near(double a, double b, double tolerance, KLocation loc) {
    if (fabs(a - b) <= tolerance) return;
    KString left = k_text_double(a), right = k_text_double(b), limit = k_text_double(tolerance);
    KString pieces[] = { K_TEXT("left: "), left, K_TEXT(", right: "), right, K_TEXT(", tolerance: "), limit };
    k_check_failed("assertNear", k_string_join(6, pieces), loc);
}

/* Files. Each returns false and fills `error` when the system call fails. */
static K_UNUSED bool k_fs_read_bytes(KString path, KString *text, KError *error) {
    if (memchr(path.data, 0, path.length)) { *error = k_runtime_error(3, K_TEXT("A file path contains a NUL character")); return false; }
    char *name = k_c_text(path);
    FILE *file = fopen(name, "rb");
    free(name);
    if (!file) { *error = k_io_error("Cannot open file"); return false; }
    KTextBuilder b = {0};
    char chunk[65536];
    size_t count;
    while ((count = fread(chunk, 1, sizeof chunk, file)) > 0) {
        KString piece = { chunk, count, NULL };
        k_text_put_bytes(&b, piece, 0, count);
    }
    bool failed = ferror(file);
    fclose(file);
    KString result = k_text_finish(&b);
    if (failed) { k_string_drop(&result); *error = k_io_error("Cannot read file"); return false; }
    *text = result;
    return true;
}
/* A position in a file beyond 2 GB needs the 64-bit calls, which Windows names its own way. */
#ifdef _WIN32
#define k_file_seek _fseeki64
#define k_file_tell _ftelli64
#else
#define k_file_seek(file, at, from) fseeko(file, (off_t)(at), from)
#define k_file_tell ftello
#endif
static FILE *k_fs_open(KString path, KError *error) {
    if (memchr(path.data, 0, path.length)) { *error = k_runtime_error(3, K_TEXT("A file path contains a NUL character")); return NULL; }
    char *name = k_c_text(path);
    FILE *file = fopen(name, "rb");
    free(name);
    if (!file) *error = k_io_error("Cannot open file");
    return file;
}
static K_UNUSED bool k_fs_size(KString path, int64_t *size, KError *error) {
    FILE *file = k_fs_open(path, error);
    if (!file) return false;
    int64_t end = k_file_seek(file, 0, SEEK_END) ? -1 : (int64_t)k_file_tell(file);
    if (end < 0) *error = k_io_error("Cannot read the size of the file");
    fclose(file);
    *size = end;
    return end >= 0;
}
/* Reads `count` bytes from `start` on, or fewer when the file ends before. */
static K_UNUSED bool k_fs_read_part(KString path, int64_t start, int64_t count, KString *bytes, KError *error) {
    if (start < 0 || count < 0) { *error = k_runtime_error(3, K_TEXT("A part of a file needs a start and a count of 0 or more")); return false; }
    int64_t size;
    if (!k_fs_size(path, &size, error)) return false;
    int64_t left = start < size ? size - start : 0;
    FILE *file = k_fs_open(path, error);
    if (!file) return false;
    KString result = k_string_new((size_t)(count < left ? count : left));
    bool ok = !k_file_seek(file, start, SEEK_SET) && fread(result.owner->bytes, 1, result.length, file) == result.length;
    fclose(file);
    if (!ok) { k_string_drop(&result); *error = k_io_error("Cannot read file"); return false; }
    *bytes = result;
    return true;
}
static K_UNUSED bool k_fs_read_file(KString path, KString *text, KError *error) {
    KString result;
    if (!k_fs_read_bytes(path, &result, error)) return false;
    if (!k_valid_utf8(result)) {
        k_string_drop(&result);
        *error = k_runtime_error(3, K_TEXT("The file is not valid UTF-8 text"));
        return false;
    }
    *text = result;
    return true;
}
static K_UNUSED bool k_fs_write_file(KString path, KString text, bool append, KError *error) {
    if (memchr(path.data, 0, path.length)) { *error = k_runtime_error(3, K_TEXT("A file path contains a NUL character")); return false; }
    char *name = k_c_text(path);
#ifdef _WIN32
    if (append) {
        HANDLE end = k_win_append_open(name);
        free(name);
        if (end == INVALID_HANDLE_VALUE) { *error = k_io_error("Cannot open file"); return false; }
        bool added = k_win_append(end, text.data, text.length);
        if (!added) *error = k_io_error("Cannot write file");
        CloseHandle(end);
        return added;
    }
#endif
    FILE *file = fopen(name, append ? "ab" : "wb");
    free(name);
    if (!file) { *error = k_io_error("Cannot open file"); return false; }
    bool ok = fwrite(text.data, 1, text.length, file) == text.length;
    ok = fclose(file) == 0 && ok;
    if (!ok) { *error = k_io_error("Cannot write file"); return false; }
    return true;
}
static K_UNUSED bool k_fs_exists(KString path) {
    if (memchr(path.data, 0, path.length)) return false;
    char *name = k_c_text(path);
    struct stat info;
    bool found = stat(name, &info) == 0;
    free(name);
    return found;
}
static K_UNUSED bool k_fs_is_dir(KString path) {
    if (memchr(path.data, 0, path.length)) return false;
    char *name = k_c_text(path);
    struct stat info;
    bool found = stat(name, &info) == 0 && S_ISDIR(info.st_mode);
    free(name);
    return found;
}
/* When a file last changed, in seconds since 1970, as std.time.now counts. */
static K_UNUSED bool k_fs_modified(KString path, double *seconds, KError *error) {
    if (memchr(path.data, 0, path.length)) { *error = k_runtime_error(3, K_TEXT("A file path contains a NUL character")); return false; }
    char *name = k_c_text(path);
#ifdef _WIN32
    wchar_t *wide = k_win_wide(name);
    WIN32_FILE_ATTRIBUTE_DATA info;
    bool found = GetFileAttributesExW(wide, GetFileExInfoStandard, &info);
    free(wide);
    if (found) {
        uint64_t ticks = (uint64_t)info.ftLastWriteTime.dwHighDateTime << 32 | info.ftLastWriteTime.dwLowDateTime;
        /* 100 ns since 1601. */
        *seconds = (double)((int64_t)ticks - INT64_C(116444736000000000)) / 1e7;
    } else {
        errno = ENOENT;
    }
#else
    struct stat info;
    bool found = stat(name, &info) == 0;
#ifdef __APPLE__
    if (found) *seconds = (double)info.st_mtimespec.tv_sec + (double)info.st_mtimespec.tv_nsec / 1e9;
#else
    if (found) *seconds = (double)info.st_mtim.tv_sec + (double)info.st_mtim.tv_nsec / 1e9;
#endif
#endif
    free(name);
    if (!found) *error = k_io_error("Cannot read file");
    return found;
}
/* The one path of a file without links in it, or "" when there is none. */
static K_UNUSED KString k_fs_real_path(KString path) {
    if (memchr(path.data, 0, path.length)) return K_TEXT("");
    char *name = k_c_text(path), *real = realpath(name, NULL);
    free(name);
    if (!real) return K_TEXT("");
    KString result = k_string_bytes(real, strlen(real));
    free(real);
    return result;
}
static K_UNUSED bool k_fs_resolve(KString path, KString *real, KError *error) {
    errno = ENOENT;
    *real = k_fs_real_path(path);
    if (real->length) return true;
    *error = k_io_error("Cannot resolve path");
    return false;
}
static K_UNUSED bool k_fs_create_dirs(KString path, KError *error) {
    if (memchr(path.data, 0, path.length)) { *error = k_runtime_error(3, K_TEXT("A file path contains a NUL character")); return false; }
    char *name = k_c_text(path);
    size_t length = strlen(name);
    for (size_t i = 1; i <= length; ++i) {
#ifdef _WIN32
        if (name[i] != '/' && name[i] != '\\' && name[i] != 0) continue;
        /* A drive such as C: is not a folder to create. */
        if (i == 2 && name[1] == ':') continue;
#else
        if (name[i] != '/' && name[i] != 0) continue;
#endif
        char saved = name[i];
        name[i] = 0;
        struct stat info;
        if (mkdir(name, 0777) != 0 && (errno != EEXIST || stat(name, &info) != 0 || !S_ISDIR(info.st_mode))) {
            *error = k_runtime_error(3, K_TEXT("Cannot create directory: a path component is not a directory or is inaccessible"));
            free(name);
            return false;
        }
        name[i] = saved;
    }
    free(name);
    return true;
}
static K_UNUSED bool k_fs_is_link(KString path) {
    if (memchr(path.data, 0, path.length)) return false;
    char *name = k_c_text(path);
#ifdef _WIN32
    wchar_t *wide = k_win_wide(name);
    DWORD kind = GetFileAttributesW(wide);
    bool link = kind != INVALID_FILE_ATTRIBUTES && kind & FILE_ATTRIBUTE_REPARSE_POINT;
    free(wide);
#else
    struct stat info;
    bool link = !lstat(name, &info) && S_ISLNK(info.st_mode);
#endif
    free(name);
    return link;
}
static K_UNUSED bool k_fs_remove(KString path, KError *error) {
    if (memchr(path.data, 0, path.length)) { *error = k_runtime_error(3, K_TEXT("A file path contains a NUL character")); return false; }
    char *name = k_c_text(path);
#ifdef _WIN32
    // `remove` of Windows refuses a folder, also an empty one.
    wchar_t *wide = k_win_wide(name);
    DWORD kind = GetFileAttributesW(wide);
    int status = kind != INVALID_FILE_ATTRIBUTES && kind & FILE_ATTRIBUTE_DIRECTORY ? _wrmdir(wide) : _wremove(wide);
    free(wide);
#else
    int status = remove(name);
#endif
    free(name);
    if (status != 0) { *error = k_io_error("Cannot remove"); return false; }
    return true;
}
static K_UNUSED bool k_fs_rename(KString from, KString to, KError *error) {
    if (memchr(from.data, 0, from.length) || memchr(to.data, 0, to.length)) { *error = k_runtime_error(3, K_TEXT("A file path contains a NUL character")); return false; }
    char *a = k_c_text(from), *b = k_c_text(to);
    int status = rename(a, b);
    free(a);
    free(b);
    if (status != 0) { *error = k_io_error("Cannot rename"); return false; }
    return true;
}
static K_UNUSED bool k_fs_copy(KString from, KString to, KError *error) {
    if (memchr(from.data, 0, from.length) || memchr(to.data, 0, to.length)) { *error = k_runtime_error(3, K_TEXT("A file path contains a NUL character")); return false; }
    char *a = k_c_text(from);
    FILE *in = fopen(a, "rb");
    free(a);
    if (!in) { *error = k_io_error("Cannot open file"); return false; }
    char *b = k_c_text(to);
#ifdef _WIN32
    /* Open without truncation so path aliases cannot erase the input. Windows has no inode
       numbers; the volume serial and file index name a file instead. */
    int descriptor = _open(b, _O_WRONLY | _O_CREAT | _O_BINARY, _S_IREAD | _S_IWRITE);
    free(b);
    if (descriptor < 0) { *error = k_io_error("Cannot create file"); fclose(in); return false; }
    BY_HANDLE_FILE_INFORMATION input_file, output_file;
    if (!GetFileInformationByHandle((HANDLE)_get_osfhandle(_fileno(in)), &input_file)
        || !GetFileInformationByHandle((HANDLE)_get_osfhandle(descriptor), &output_file)) {
        *error = k_io_error("Cannot inspect files for copying");
        _close(descriptor);
        fclose(in);
        return false;
    }
    if (input_file.dwVolumeSerialNumber == output_file.dwVolumeSerialNumber
        && input_file.nFileIndexHigh == output_file.nFileIndexHigh
        && input_file.nFileIndexLow == output_file.nFileIndexLow) {
        *error = k_runtime_error(3, K_TEXT("Cannot copy a file onto itself"));
        _close(descriptor);
        fclose(in);
        return false;
    }
    if (_chsize_s(descriptor, 0) != 0) {
        *error = k_io_error("Cannot truncate destination file");
        _close(descriptor);
        fclose(in);
        return false;
    }
#else
    /* Open without truncation so path aliases cannot erase the input. */
    int descriptor = open(b, O_WRONLY | O_CREAT, 0666);
    free(b);
    if (descriptor < 0) { *error = k_io_error("Cannot create file"); fclose(in); return false; }
    struct stat input_info, output_info;
    if (fstat(fileno(in), &input_info) != 0 || fstat(descriptor, &output_info) != 0) {
        *error = k_io_error("Cannot inspect files for copying");
        close(descriptor);
        fclose(in);
        return false;
    }
    if (input_info.st_dev == output_info.st_dev && input_info.st_ino == output_info.st_ino) {
        *error = k_runtime_error(3, K_TEXT("Cannot copy a file onto itself"));
        close(descriptor);
        fclose(in);
        return false;
    }
    if (S_ISREG(output_info.st_mode) && ftruncate(descriptor, 0) != 0) {
        *error = k_io_error("Cannot truncate destination file");
        close(descriptor);
        fclose(in);
        return false;
    }
#endif
    FILE *out = fdopen(descriptor, "wb");
    if (!out) {
        *error = k_io_error("Cannot create file stream");
        close(descriptor);
        fclose(in);
        return false;
    }
    char chunk[65536];
    size_t count;
    bool ok = true;
    while (ok && (count = fread(chunk, 1, sizeof chunk, in)) > 0) ok = fwrite(chunk, 1, count, out) == count;
    ok = !ferror(in) && ok;
    fclose(in);
    ok = fclose(out) == 0 && ok;
    if (!ok) { *error = k_io_error("Cannot copy file"); return false; }
    return true;
}
static int k_fs_name_order(const void *a, const void *b) {
    const KString *x = a, *y = b;
    size_t n = x->length < y->length ? x->length : y->length;
    int order = memcmp(x->data, y->data, n);
    return order ? order : (x->length > y->length) - (x->length < y->length);
}
/* Entry names in byte order, without `.` and `..`. The caller frees the array. */
static K_UNUSED bool k_fs_list_dir(KString path, KString **names, size_t *count, KError *error) {
    if (memchr(path.data, 0, path.length)) { *error = k_runtime_error(3, K_TEXT("A file path contains a NUL character")); return false; }
    char *name = k_c_text(path);
    DIR *directory = opendir(name);
    free(name);
    if (!directory) { *error = k_io_error("Cannot open directory"); return false; }
    size_t capacity = 16;
    *count = 0;
    *names = malloc(capacity * sizeof **names);
    if (!*names) k_fatal("Out of memory");
    struct dirent *entry;
    while ((entry = readdir(directory))) {
        if (!strcmp(entry->d_name, ".") || !strcmp(entry->d_name, "..")) continue;
        if (*count == capacity) {
            capacity *= 2;
            KString *grown = realloc(*names, capacity * sizeof **names);
            if (!grown) k_fatal("Out of memory");
            *names = grown;
        }
        (*names)[(*count)++] = k_string_bytes(entry->d_name, strlen(entry->d_name));
    }
    closedir(directory);
    qsort(*names, *count, sizeof **names, k_fs_name_order);
    return true;
}
/* The names of k_fs_list_dir, each behind a letter and ended by a NUL: `d` for a folder and `f` for
   anything else, or the capital for a link to one. */
static K_UNUSED bool k_fs_entries(KString path, KString *text, KError *error) {
    KString *names;
    size_t count;
    if (!k_fs_list_dir(path, &names, &count, error)) return false;
    KTextBuilder all = {0};
    for (size_t i = 0; i < count; ++i) {
        if (k_valid_utf8(names[i])) {
            bool slash = path.length && path.data[path.length - 1] == '/';
            KString full = k_string_join(3, (KString[]){ path, slash ? K_TEXT("") : K_TEXT("/"), names[i] });
            bool folder = k_fs_is_dir(full), link = k_fs_is_link(full);
            k_string_drop(&full);
            k_text_put(&all, folder ? (link ? 'D' : 'd') : link ? 'F' : 'f');
            k_text_put_bytes(&all, names[i], 0, names[i].length);
            k_text_put(&all, 0);
        }
        k_string_drop(&names[i]);
    }
    free(names);
    *text = k_text_finish(&all);
    return true;
}
static K_UNUSED bool k_fs_temp_dir(KString *path, KError *error) {
#ifdef _WIN32
    wchar_t wide[MAX_PATH + 1];
    char folder[MAX_PATH * 3 + 1];
    DWORD found = GetTempPathW(MAX_PATH + 1, wide);
    if (!found || found > MAX_PATH || !WideCharToMultiByte(CP_UTF8, 0, wide, -1, folder, (int)sizeof folder, NULL, NULL)) {
        *error = k_io_error("Cannot find the temporary folder");
        return false;
    }
    const char *base = folder;
#else
    const char *base = getenv("TMPDIR");
    if (!base || !*base) base = "/tmp";
#endif
    char pattern[4096];
    char last = base[strlen(base) - 1];
    int length = snprintf(pattern, sizeof pattern, "%s%skestrel-XXXXXX", base, last == '/' || last == '\\' ? "" : "/");
    if (length < 0 || (size_t)length >= sizeof pattern || !mkdtemp(pattern)) {
        *error = k_io_error("Cannot create a temporary directory");
        return false;
    }
    *path = k_string_bytes(pattern, strlen(pattern));
    return true;
}

/* Console and process. */
static K_UNUSED void k_os_write(KString text, bool error_stream) {
    FILE *stream = error_stream ? stderr : stdout;
    flockfile(stream);
    if (text.length && fwrite(text.data, 1, text.length, stream) != text.length)
        k_fatal("Cannot write output");
    funlockfile(stream);
}
/* False when the variable is not set, or holds bytes that are not text. */
static K_UNUSED bool k_os_env(KString name, KString *value) {
    if (memchr(name.data, 0, name.length)) return false;
    char *key = k_c_text(name);
    const char *found = getenv(key);
    free(key);
    if (!found || !k_valid_utf8((KString){(char *)found, strlen(found), NULL})) return false;
    *value = k_string_bytes(found, strlen(found));
    return true;
}
static K_UNUSED KString k_os_cwd(void) {
    char buffer[4096];
    if (!getcwd(buffer, sizeof buffer)) return k_empty;
    KString path = { buffer, strlen(buffer), NULL };
    if (!k_valid_utf8(path)) k_fatal("The working directory's path is not valid UTF-8");
    return k_string_bytes(buffer, path.length);
}
/* The file name of the running program: argv[0] without its folders and without `.exe`. Empty
   until main sets it. */
static const char *k_program_path = "";
static K_UNUSED char *const *k_program_arguments;
static K_UNUSED KString k_os_program(void) {
    const char *name = k_program_path;
    for (const char *at = k_program_path; *at; at++) {
        if (*at == '/' || *at == '\\') name = at + 1;
    }
    size_t length = strlen(name);
    if (length > 4 && memcmp(name + length - 4, ".exe", 4) == 0) length -= 4;
    return k_string_bytes(name, length);
}
_Noreturn static K_UNUSED void k_os_exit(int64_t code) {
    fflush(stdout);
    fflush(stderr);
    exit((int)(code & 255));
}
/* A String always holds valid UTF-8, so a command that writes other bytes gives an error.
   Many Windows programs write in the console's code page, so there those bytes are read
   with that page. */
static K_UNUSED bool k_os_output_text(KString bytes, KString *output, KError *error) {
#ifdef _WIN32
    if (!k_valid_utf8(bytes) && bytes.length <= INT_MAX) {
        UINT page = GetConsoleOutputCP();
        if (!page || page == CP_UTF8) page = GetOEMCP();
        int units = MultiByteToWideChar(page, MB_ERR_INVALID_CHARS, bytes.data, (int)bytes.length, NULL, 0);
        wchar_t *wide = units > 0 ? calloc((size_t)units + 1, sizeof *wide) : NULL;
        if (wide && MultiByteToWideChar(page, MB_ERR_INVALID_CHARS, bytes.data, (int)bytes.length, wide, units) == units) {
            int size = WideCharToMultiByte(CP_UTF8, 0, wide, units, NULL, 0, NULL, NULL);
            char *text = size > 0 ? malloc((size_t)size) : NULL;
            if (text && WideCharToMultiByte(CP_UTF8, 0, wide, units, text, size, NULL, NULL) == size) {
                k_string_drop(&bytes);
                bytes = k_string_bytes(text, (size_t)size);
            }
            free(text);
        }
        free(wide);
    }
#endif
    if (!k_valid_utf8(bytes)) {
        k_string_drop(&bytes);
        *error = k_runtime_error(3, K_TEXT("The command's output is not valid UTF-8 text"));
        return false;
    }
    *output = bytes;
    return true;
}
/* Reads a pipe to its end. */
static K_UNUSED KString k_os_drain(FILE *pipe) {
    KTextBuilder b = {0};
    char chunk[4096];
    size_t count;
    while ((count = fread(chunk, 1, sizeof chunk, pipe)) > 0) {
        KString piece = { chunk, count, NULL };
        k_text_put_bytes(&b, piece, 0, count);
    }
    return k_text_finish(&b);
}
/* Runs a command through the system shell, sh or cmd.exe on Windows, and captures its
   standard output. */
static K_UNUSED bool k_os_run(KString command, int64_t *status, KString *output, KError *error) {
    if (memchr(command.data, 0, command.length)) { *error = k_runtime_error(3, K_TEXT("A command contains a NUL character")); return false; }
    char *text = k_c_text(command);
    fflush(stdout);
    FILE *pipe = popen(text, "r");
    free(text);
    if (!pipe) { *error = k_io_error("Cannot run command"); return false; }
    KString bytes = k_os_drain(pipe);
    int code = pclose(pipe);
    *status = code == -1 ? -1 : WIFEXITED(code) ? WEXITSTATUS(code) : 128 + WTERMSIG(code);
    return k_os_output_text(bytes, output, error);
}

#ifdef _WIN32
/* Adds one argument the way CommandLineToArgvW and the C runtime split a command line:
   backslashes are doubled only in front of a quote. */
static K_UNUSED void k_os_quote(KTextBuilder *line, const char *argument) {
    size_t length = strlen(argument);
    if (length && !strpbrk(argument, " \t\n\v\"")) {
        k_text_put_bytes(line, (KString){(char *)argument, length, NULL}, 0, length);
        return;
    }
    KString quote = K_TEXT("\""), slash = K_TEXT("\\");
    k_text_put_bytes(line, quote, 0, 1);
    for (size_t i = 0;; ++i) {
        size_t slashes = 0;
        while (argument[i] == '\\') { ++i; ++slashes; }
        if (!argument[i] || argument[i] == '"') slashes *= 2;
        if (argument[i] == '"') ++slashes;
        while (slashes--) k_text_put_bytes(line, slash, 0, 1);
        if (!argument[i]) break;
        k_text_put_bytes(line, (KString){(char *)argument + i, 1, NULL}, 0, 1);
    }
    k_text_put_bytes(line, quote, 0, 1);
}
/* cmd.exe reads the arguments of a batch file by its own rules, which no quoting makes safe. */
static K_UNUSED bool k_os_is_batch(const wchar_t *path) {
    size_t length = wcslen(path);
    while (length && (path[length - 1] == L' ' || path[length - 1] == L'.')) --length;
    return length >= 4 && (!_wcsnicmp(path + length - 4, L".bat", 4) || !_wcsnicmp(path + length - 4, L".cmd", 4));
}
/* The file that a program's name means, or NULL with an error. The caller frees it. */
static K_UNUSED wchar_t *k_win_program(const char *program, KError *error) {
    wchar_t *name = k_win_wide(program), *path = NULL;
    wchar_t *found = calloc(32768, sizeof *found);
    if (!found) k_fatal("Out of memory");
    /* By itself, SearchPathW takes a program of the current folder before one on PATH. */
    if (!wcspbrk(name, L"/\\:")) {
        DWORD room = GetEnvironmentVariableW(L"PATH", NULL, 0);
        path = calloc((size_t)room + 1, sizeof *path);
        if (!path) k_fatal("Out of memory");
        GetEnvironmentVariableW(L"PATH", path, room + 1);
    }
    DWORD size = path && !*path ? 0 : SearchPathW(path, name, L".exe", 32768, found, NULL);
    free(path);
    free(name);
    if (!size || size >= 32768) {
        free(found);
        errno = ENOENT;
        *error = k_io_error("Cannot run command");
        return NULL;
    }
    if (k_os_is_batch(found)) {
        free(found);
        *error = k_runtime_error(3, K_TEXT("A batch file needs the shell; pass the command as one String"));
        return NULL;
    }
    return found;
}
static K_UNUSED wchar_t *k_win_command_line(char **words) {
    KTextBuilder text = {0};
    for (size_t i = 0; words[i]; ++i) {
        if (i) k_text_put_bytes(&text, K_TEXT(" "), 0, 1);
        k_os_quote(&text, words[i]);
    }
    KString joined = k_text_finish(&text);
    char *plain = k_c_text(joined);
    k_string_drop(&joined);
    wchar_t *line = k_win_wide(plain);
    free(plain);
    return line;
}
/* The environment block for CreateProcessW: this program's own, with the settings of `extra` in
   place of the ones with the same name. */
static K_UNUSED wchar_t *k_win_environment(char **extra) {
    wchar_t *own = GetEnvironmentStringsW();
    size_t used = 0, room = 2, count = 0;
    for (wchar_t *at = own; *at; at += wcslen(at) + 1) room += wcslen(at) + 1;
    while (extra[count]) room += strlen(extra[count++]) + 1;
    wchar_t **added = calloc(count + 1, sizeof *added), *block = calloc(room, sizeof *block);
    if (!added || !block) k_fatal("Out of memory");
    for (size_t i = 0; i < count; ++i) added[i] = k_win_wide(extra[i]);
    for (wchar_t *at = own; *at; at += wcslen(at) + 1) {
        /* A name such as `=C:` starts with the sign that ends the others. */
        const wchar_t *equals = wcschr(at + 1, L'=');
        size_t name = equals ? (size_t)(equals - at) + 1 : wcslen(at);
        bool replaced = false;
        for (size_t i = 0; i < count; ++i) replaced |= !_wcsnicmp(at, added[i], name);
        if (replaced) continue;
        wcscpy(block + used, at);
        used += wcslen(at) + 1;
    }
    for (size_t i = 0; i < count; ++i) {
        wcscpy(block + used, added[i]);
        used += wcslen(added[i]) + 1;
        free(added[i]);
    }
    free(added);
    FreeEnvironmentStringsW(own);
    return block;
}
#else
#include <spawn.h>
extern char **environ;
#endif
/* Starts a program with these arguments, without a shell, and captures its standard output.
   `words` ends with NULL; its first item is the program, found on PATH. */
static K_UNUSED bool k_os_run_words(char **words, int64_t *status, KString *output, KError *error) {
    fflush(stdout);
#ifdef _WIN32
    wchar_t *found = k_win_program(words[0], error);
    if (!found) return false;
    wchar_t *line = k_win_command_line(words);
    SECURITY_ATTRIBUTES shared = { sizeof shared, NULL, TRUE };
    HANDLE reader, writer;
    if (!CreatePipe(&reader, &writer, &shared, 0)) { free(found); free(line); errno = EMFILE; *error = k_io_error("Cannot run command"); return false; }
    SetHandleInformation(reader, HANDLE_FLAG_INHERIT, 0);
    /* Only these three handles go to the child, so another thread's pipe never does. */
    HANDLE given[3] = { GetStdHandle(STD_INPUT_HANDLE), writer, GetStdHandle(STD_ERROR_HANDLE) };
    HANDLE passed[3];
    DWORD count = 0;
    for (int i = 0; i < 3; ++i) {
        if (!given[i] || given[i] == INVALID_HANDLE_VALUE) continue;
        if (!SetHandleInformation(given[i], HANDLE_FLAG_INHERIT, HANDLE_FLAG_INHERIT)) { given[i] = NULL; continue; }
        bool seen = false;
        for (DWORD j = 0; j < count; ++j) seen |= passed[j] == given[i];
        if (!seen) passed[count++] = given[i];
    }
    STARTUPINFOEXW start = {0};
    start.StartupInfo.cb = sizeof start;
    start.StartupInfo.dwFlags = STARTF_USESTDHANDLES;
    start.StartupInfo.hStdInput = given[0];
    start.StartupInfo.hStdOutput = writer;
    start.StartupInfo.hStdError = given[2];
    SIZE_T room = 0;
    InitializeProcThreadAttributeList(NULL, 1, 0, &room);
    start.lpAttributeList = malloc(room);
    if (!start.lpAttributeList) k_fatal("Out of memory");
    PROCESS_INFORMATION child;
    bool listed = InitializeProcThreadAttributeList(start.lpAttributeList, 1, 0, &room);
    bool started = listed &&
        UpdateProcThreadAttribute(start.lpAttributeList, 0, PROC_THREAD_ATTRIBUTE_HANDLE_LIST, passed, count * sizeof *passed, NULL, NULL) &&
        CreateProcessW(found, line, NULL, NULL, TRUE, EXTENDED_STARTUPINFO_PRESENT, NULL, NULL, &start.StartupInfo, &child);
    if (listed) DeleteProcThreadAttributeList(start.lpAttributeList);
    free(start.lpAttributeList);
    free(found);
    free(line);
    CloseHandle(writer);
    if (!started) { CloseHandle(reader); errno = EACCES; *error = k_io_error("Cannot run command"); return false; }
    CloseHandle(child.hThread);
    FILE *pipe = _fdopen(_open_osfhandle((intptr_t)reader, _O_RDONLY | _O_BINARY), "rb");
    if (!pipe) k_fatal("Cannot read a command's output");
    KString bytes = k_os_drain(pipe);
    fclose(pipe);
    WaitForSingleObject(child.hProcess, INFINITE);
    DWORD code = 0;
    GetExitCodeProcess(child.hProcess, &code);
    CloseHandle(child.hProcess);
    *status = (int64_t)(int32_t)code;
#else
    int ends[2];
    if (pipe(ends)) { *error = k_io_error("Cannot run command"); return false; }
    fcntl(ends[0], F_SETFD, FD_CLOEXEC);
    fcntl(ends[1], F_SETFD, FD_CLOEXEC);
    posix_spawn_file_actions_t actions;
    pid_t child;
    int failed = posix_spawn_file_actions_init(&actions);
    if (!failed) {
        failed = posix_spawn_file_actions_adddup2(&actions, ends[1], STDOUT_FILENO);
        if (!failed) failed = posix_spawnp(&child, words[0], &actions, NULL, words, environ);
        posix_spawn_file_actions_destroy(&actions);
    }
    close(ends[1]);
    if (failed) { close(ends[0]); errno = failed; *error = k_io_error("Cannot run command"); return false; }
    FILE *pipe = fdopen(ends[0], "r");
    if (!pipe) k_fatal("Cannot read a command's output");
    KString bytes = k_os_drain(pipe);
    fclose(pipe);
    int code = 0;
    pid_t done;
    while ((done = waitpid(child, &code, 0)) < 0 && errno == EINTR) {}
    *status = done < 0 ? -1 : WIFEXITED(code) ? WEXITSTATUS(code) : 128 + WTERMSIG(code);
#endif
    return k_os_output_text(bytes, output, error);
}

/* std.mcp: an agent reads the standard output. Its replies keep the real one, and whatever a tool
   or a command it runs prints goes to the standard error. */
static FILE *k_agent_output;
static K_UNUSED void k_agent_claim_output(void) {
    if (k_agent_output) return;
    fflush(stdout);
#ifdef _WIN32
    int kept = _dup(1);
    if (kept >= 0) k_agent_output = _fdopen(kept, "wb");
    if (!k_agent_output || _dup2(2, 1)) k_fatal("Cannot keep the standard output for the agent");
#else
    int kept = fcntl(1, F_DUPFD_CLOEXEC, 3);
    if (kept >= 0) k_agent_output = fdopen(kept, "w");
    if (!k_agent_output || dup2(2, 1) < 0) k_fatal("Cannot keep the standard output for the agent");
#endif
}
/* Writes one line. False when the agent is gone. */
static K_UNUSED bool k_agent_send(KString text) {
    FILE *out = k_agent_output ? k_agent_output : stdout;
    fflush(stdout);
    flockfile(out);
    bool sent = (!text.length || fwrite(text.data, 1, text.length, out) == text.length)
        && fputc('\n', out) != EOF && !fflush(out);
    funlockfile(out);
    return sent;
}

/* Clocks. */
/* Seconds that local time is ahead of UTC at a Unix time, by the rules of that date. */
static K_UNUSED int64_t k_time_local_offset(int64_t at, KLocation where) {
#ifdef _WIN32
    const int64_t epoch = INT64_C(11644473600);
    if (at > -epoch && at < INT64_C(900000000000)) {
        ULARGE_INTEGER ticks;
        ticks.QuadPart = (ULONGLONG)(at + epoch) * 10000000u;
        FILETIME utc_file = { ticks.LowPart, ticks.HighPart }, local_file;
        SYSTEMTIME utc, local;
        /* The Ex call uses the rules Windows keeps for each past year. */
        if (FileTimeToSystemTime(&utc_file, &utc) && SystemTimeToTzSpecificLocalTimeEx(NULL, &utc, &local) &&
            SystemTimeToFileTime(&local, &local_file)) {
            ULARGE_INTEGER moved = { { local_file.dwLowDateTime, local_file.dwHighDateTime } };
            return ((int64_t)moved.QuadPart - (int64_t)ticks.QuadPart) / 10000000;
        }
    }
#else
    time_t moment = (time_t)at;
    struct tm local;
    if ((int64_t)moment == at && localtime_r(&moment, &local)) return (int64_t)local.tm_gmtoff;
#endif
    k_trap(where, "The time is outside the range of the system calendar");
}
static K_UNUSED double k_time_now(void) {
    struct timespec now;
    clock_gettime(CLOCK_REALTIME, &now);
    return (double)now.tv_sec + (double)now.tv_nsec / 1e9;
}
static K_UNUSED int64_t k_time_monotonic(void) {
    struct timespec now;
    clock_gettime(CLOCK_MONOTONIC, &now);
    return (int64_t)now.tv_sec * 1000000000 + now.tv_nsec;
}
static K_UNUSED void k_time_sleep(double seconds) {
    if (!(seconds > 0)) return;
    struct timespec wait = { (time_t)seconds, (long)((seconds - (double)(time_t)seconds) * 1e9) };
    while (nanosleep(&wait, &wait) != 0 && errno == EINTR) {}
}

/* Bytes share counted storage with String, but only decodeUtf8 can cross the type boundary. */
static K_UNUSED KString k_bytes_slice(KString bytes, int64_t start, int64_t end) {
    int64_t n = (int64_t)bytes.length;
    if (start < 0) start += n;
    if (end < 0) end += n;
    if (start < 0) start = 0; if (start > n) start = n;
    if (end < start) end = start; if (end > n) end = n;
    return k_string_bytes(bytes.data + start, (size_t)(end - start));
}
/* Where `part` starts in `bytes`, at `from` or later, or -1. */
static K_UNUSED int64_t k_bytes_find(KString bytes, KString part, int64_t from) {
    size_t at = from < 0 ? 0 : (size_t)from;
    if (at > bytes.length || part.length > bytes.length - at) return -1;
    if (!part.length) return (int64_t)at;
    const char *last = bytes.data + bytes.length - part.length;
    for (const char *each = bytes.data + at; each <= last; ++each) {
        each = memchr(each, part.data[0], (size_t)(last - each) + 1);
        if (!each) return -1;
        if (!memcmp(each, part.data, part.length)) return each - bytes.data;
    }
    return -1;
}
static K_UNUSED KString k_bytes_hex(KString bytes) {
    const char *digits = "0123456789abcdef";
    KString result = k_string_new(bytes.length > SIZE_MAX / 2 ? (k_fatal("Byte sequence is too large"), 0) : bytes.length * 2);
    for (size_t i = 0; i < bytes.length; ++i) {
        unsigned char b = (unsigned char)bytes.data[i];
        result.owner->bytes[2*i] = digits[b >> 4]; result.owner->bytes[2*i+1] = digits[b & 15];
    }
    return result;
}

/* Work that ends on another thread, such as the output of a program, calls this to wake the loop of
   an app. Kestrel UI gives its own function and the app that it belongs to. */
static void (*_Atomic k_wake_call)(double);
static _Atomic double k_wake_app;
static K_UNUSED void k_wake_with(int64_t call, double app) {
    atomic_store(&k_wake_app, app);
    atomic_store(&k_wake_call, (void (*)(double))(intptr_t)call);
}
static K_UNUSED void k_wake(void) {
    void (*call)(double) = atomic_load(&k_wake_call);
    if (call) call(atomic_load(&k_wake_app));
}
/* The moment some seconds from now, for a wait that ends then. */
static K_UNUSED struct timespec k_until(double seconds) {
    struct timespec until;
    clock_gettime(CLOCK_REALTIME, &until);
    if (!(seconds > 0)) seconds = 0;
    if (seconds > 1e8) seconds = 1e8;
    int64_t nanos = until.tv_nsec + (int64_t)((seconds - floor(seconds)) * 1e9);
    until.tv_sec += (time_t)floor(seconds) + (time_t)(nanos / 1000000000);
    until.tv_nsec = (long)(nanos % 1000000000);
    return until;
}
/* Bytes as text, with U+FFFD for each byte that is no part of a character. It takes `bytes`. */
static K_UNUSED KString k_utf8_mended(KString bytes) {
    if (k_valid_utf8(bytes)) return bytes;
    KTextBuilder text = {0};
    size_t at = 0;
    while (at < bytes.length) {
        unsigned char c = (unsigned char)bytes.data[at];
        size_t size = c < 0x80 ? 1 : c >= 0xf0 ? 4 : c >= 0xe0 ? 3 : 2;
        if (at + size <= bytes.length && k_valid_utf8((KString){bytes.data + at, size, NULL})) {
            k_text_put_bytes(&text, bytes, at, at + size);
            at += size;
        } else {
            k_text_put(&text, 0xfffd);
            ++at;
        }
    }
    k_string_drop(&bytes);
    return k_text_finish(&text);
}
/* What C code left behind a pointer. A NULL is empty, and a length below 0 means up to the NUL. */
static K_UNUSED KString k_c_read_bytes(const void *data, int64_t length) {
    return data && length > 0 ? k_string_bytes(data, (size_t)length) : k_empty;
}
static K_UNUSED KString k_c_read_text(const void *data, int64_t length) {
    if (data && length < 0) length = (int64_t)strlen(data);
    return k_utf8_mended(k_c_read_bytes(data, length));
}
