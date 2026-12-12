import java.awt.geom.Rectangle2D;
import java.io.OutputStream;
import java.nio.file.Files;
import java.nio.file.Path;
import java.time.Instant;
import java.time.LocalDateTime;
import java.util.Date;
import java.util.HashMap;
import java.util.Map;

import com.healthmarketscience.jackcess.ColumnBuilder;
import com.healthmarketscience.jackcess.DataType;
import com.healthmarketscience.jackcess.Database;
import com.healthmarketscience.jackcess.DatabaseBuilder;
import com.healthmarketscience.jackcess.TableBuilder;
import org.apache.poi.hslf.usermodel.HSLFSlideShow;
import org.apache.poi.hslf.usermodel.HSLFTextBox;

// 用 Apache POI 5.4.1 和 Jackcess 4.0.8 写入并读回 PPT 与 MDB。两者均为 Apache-2.0。
class M1ParseOffice {
    private static final String MARK = "【测试样本·虚拟数据】";
    private static final String[] TOPICS = {"清算对账演练", "柜面切换核对", "报表归档抽查"};

    public static void main(String[] args) throws Exception {
        Path output = Files.createDirectories(Path.of(args[0]));
        for (int n = 1; n <= TOPICS.length; n++) {
            writeSlides(output.resolve("slides-" + n + ".ppt"), n, false);
            writeSlides(output.resolve("dps-source-" + n + ".ppt"), n, true);
            writeDatabase(output.resolve("catalog-" + n + ".mdb"), n);
        }
    }

    private static void writeSlides(Path path, int index, boolean review) throws Exception {
        String title = TOPICS[index - 1] + (review ? "复核记录" : "交接提纲");
        String endpoint = (review ? "review-" : "slides-") + index + ".lanchuan.example";
        try (var slides = new HSLFSlideShow()) {
            var information = slides.getSlideShowImpl().getSummaryInformation();
            if (information == null) {
                slides.getSlideShowImpl().createInformationProperties();
                information = slides.getSlideShowImpl().getSummaryInformation();
            }
            information.setTitle(title);
            var stamp = Date.from(Instant.parse("2026-12-01T00:00:00Z"));
            information.setCreateDateTime(stamp);
            information.setLastSaveDateTime(stamp);
            var slide = slides.createSlide();
            var text = new HSLFTextBox();
            text.setAnchor(new Rectangle2D.Double(80, 80, 560, 240));
            text.setText(title + "\n资源登记：" + endpoint + "\n" + MARK);
            slide.addShape(text);
            try (OutputStream out = Files.newOutputStream(path)) {
                slides.write(out);
            }
        }
        try (var in = Files.newInputStream(path); var slides = new HSLFSlideShow(in)) {
            if (!slides.getSlides().getFirst().getShapes().stream()
                    .anyMatch(shape -> shape instanceof HSLFTextBox box && box.getText().contains(MARK))) {
                throw new IllegalStateException("PPT 标记未读回");
            }
        }
    }

    private static void writeDatabase(Path path, int index) throws Exception {
        Files.deleteIfExists(path);
        String endpoint = "catalog-" + index + ".lanchuan.example";
        try (var db = DatabaseBuilder.create(Database.FileFormat.V2000, path.toFile())) {
            var table = new TableBuilder("ArchiveInventory")
                    .addColumn(new ColumnBuilder("Scenario", DataType.TEXT))
                    .addColumn(new ColumnBuilder("Endpoint", DataType.TEXT))
                    .addColumn(new ColumnBuilder("Fixture", DataType.TEXT))
                    .toTable(db);
            table.addRow(TOPICS[index - 1], endpoint, MARK);
            var objects = db.getSystemTable("MSysObjects");
            var fixed = LocalDateTime.of(2026, 12, 1, 0, 0);
            var cursor = objects.getDefaultCursor();
            if (cursor.findFirstRow(Map.of("Name", "ArchiveInventory"))) {
                cursor.updateCurrentRowFromMap(new HashMap<>(Map.of("DateCreate", fixed, "DateUpdate", fixed)));
            }
        }
        try (var db = DatabaseBuilder.open(path.toFile())) {
            var row = db.getTable("ArchiveInventory").iterator().next();
            if (!MARK.equals(row.get("Fixture")) || !endpoint.equals(row.get("Endpoint"))) {
                throw new IllegalStateException("MDB 样本未按原值读回");
            }
        }
    }
}
