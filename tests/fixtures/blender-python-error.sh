#!/bin/sh
# Blender processes flags in order. A Python exception leaves the exit code
# at zero unless --python-exit-code was set before the expression.
code=0
while [ "$#" -gt 0 ]; do
    case "$1" in
        --python-exit-code) shift; code="$1" ;;
        --python-expr)
            echo "Simulated Blender Python exception" >&2
            exit "$code" ;;
    esac
    shift
done
exit 2
