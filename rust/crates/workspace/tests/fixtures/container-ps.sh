#!/bin/sh
format=$(printf '{{.ID}}\t{{.Names}}\t{{.Image}}\t{{.Status}}')
if [ "$#" -ne 4 ] || [ "$1" != ps ] || [ "$2" != --no-trunc ] ||
   [ "$3" != --format ] || [ "$4" != "$format" ]; then
    printf 'Unexpected container listing argument: <%s>\n' "$@" >&2
    exit 1
fi
printf 'abc123\tweb,alias\tnginx:1\tUp 2 hours\n'
