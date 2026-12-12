package uk.ccez.clock

import java.io.File
import java.nio.file.Files
import java.nio.file.StandardCopyOption

/** Keep the previous copy intact if writing or replacing the file fails. */
internal fun File.replaceText(text: String) {
    val tmp = File.createTempFile("save-", ".tmp", requireNotNull(parentFile))
    try {
        tmp.outputStream().use {
            it.write(text.toByteArray())
            it.fd.sync()
        }
        Files.move(tmp.toPath(), toPath(), StandardCopyOption.ATOMIC_MOVE, StandardCopyOption.REPLACE_EXISTING)
    } finally {
        tmp.delete()
    }
}
