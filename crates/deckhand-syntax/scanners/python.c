// The scanner saves its open indents in a buffer of 1024 bytes and stops one entry too late when they don't
// fit. Tree-sitter then ends the whole process. With a smaller size here, the last entry still fits.
#include "../../../vendor/tree-sitter/grammars/python/src/tree_sitter/parser.h"
#undef TREE_SITTER_SERIALIZATION_BUFFER_SIZE
#define TREE_SITTER_SERIALIZATION_BUFFER_SIZE 1020
#include "../../../vendor/tree-sitter/grammars/python/src/scanner.c"
