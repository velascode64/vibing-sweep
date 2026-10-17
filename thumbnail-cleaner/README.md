# Thumbnail Cleaner

Herramienta Rust independiente para localizar imágenes pequeñas que podrían ser miniaturas en un disco o carpeta.

## Uso

Desde esta carpeta:

```sh
cargo run --release -- /Volumes/NOMBRE_DEL_DISCO --sample 10
```

La primera ejecución solo muestra 10 candidatos y no borra nada. La muestra aparece ordenada de menor a mayor tamaño. Por defecto considera imágenes de hasta 512 KB; puedes cambiarlo:

```sh
cargo run --release -- /Volumes/NOMBRE_DEL_DISCO --max-kb 300 --sample 10
```

Para buscar fotos especialmente pequeñas, usa un límite menor, por ejemplo 100 KB:

```sh
cargo run --release -- /Volumes/NOMBRE_DEL_DISCO --max-kb 100 --sample 10
```

Para buscar por dimensiones, que suele ser más fiable para miniaturas de WhatsApp:

```sh
cargo run --release -- "/Volumes/ELIZA/Fotos/WhatsApp Images 2019" --max-dimension 640 --sample 10
```

Esto selecciona imágenes cuya anchura y altura sean como máximo 640 píxeles, independientemente de su peso en KB. La muestra imprime tamaño, dimensiones y ruta.

Para contar todos los candidatos sin mostrar la lista ni borrar nada:

```sh
cargo run --release -- /Volumes/NOMBRE_DEL_DISCO --max-kb 300 --count-only
```

Cuando confirmes que la muestra es correcta:

```sh
cargo run --release -- /Volumes/NOMBRE_DEL_DISCO --max-kb 300 --delete
```

Por seguridad, el borrado se hace en lotes de 100 archivos y pide escribir exactamente `BORRAR` antes de cada lote. Puedes cambiar el tamaño:

```sh
cargo run --release -- /Volumes/NOMBRE_DEL_DISCO --max-kb 300 --batch-size 1000 --delete
```

También existe `--yes` para ejecución no interactiva, siempre junto con `--delete`; en ese caso borra todos los lotes sin preguntar.

Nota: incluye imágenes pequeñas por tamaño y también archivos cuyo nombre contiene `thumb` o `thumbnail`. No sigue enlaces simbólicos.

## Limpiar otros archivos y carpetas vacías

Para revisar archivos temporales, bases de datos, ejecutables, comprimidos y similares, excluyendo multimedia y documentos:

```sh
cargo run --release -- "/Volumes/NOMBRE_DEL_DISCO" --delete-non-media --sample 10
```

Para contar sin borrar, añade `--count-only`. Para borrar carpetas vacías:

```sh
cargo run --release -- "/Volumes/NOMBRE_DEL_DISCO" --delete-empty-dirs
```

Estas opciones requieren confirmación escribiendo `BORRAR`; `--yes` la omite. La carpeta raíz nunca se elimina.
