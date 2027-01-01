# std.kesplot

Plotting with a matplotlib-shaped API: a `Figure` holds panels, an `Axes` draws,
and styles are values.

```kestrel
import std.kesplot

let figure := Figure()
figure.plot([1.0, 2.0, 3.0], [2.0, 4.0, 3.0], label = "trend")
figure.xLabel("step")
figure.save("plot.svg", dpi = 144)?
```

Every member of the module follows, under its path from the package root, such
as `kesplot.Figure.plot` or `kesplot.Style.dark`.


### Types

- `kesplot.Style`: A named set of plotting defaults.
- `kesplot.Figure`: A drawing surface: axes, panels, size and a save path.

### Style

| Member | Signature | What it does |
|---|---|---|
| `kesplot.Style.copy` | `Style.copy() : Style` | A copy of the style. Changing it leaves the original alone. |
| `kesplot.Style.isSerif` | `Style.isSerif() : Bool` | Whether the style uses a serif font. |
| `kesplot.Style.isMono` | `Style.isMono() : Bool` | Whether the style uses a monospaced font. |
| `kesplot.Style.withFontSize` | `Style.withFontSize(size : double) : Style` | A copy with this font size for the text, the labels, the ticks and the legend. |
| `kesplot.Style.withFontFamily` | `Style.withFontFamily(family : String, kind : String) : Style` | A copy with this font family. `kind` is "serif", "sans" or "mono". |
| `kesplot.Style.withColors` | `Style.withColors(colors : List[String]) : Style` | A copy that takes the colours of new plots from this list, in turn. |
| `kesplot.Style.withFigureSize` | `Style.withFigureSize(width : double, height : double) : Style` | A copy with this figure size in inches. |

### Functions

| Member | Signature | What it does |
|---|---|---|
| `kesplot.Style.componentNames` | `Style.componentNames() : List[String]` | The names of the layers that `byName` can join with `+`. |
| `kesplot.Style.names` | `Style.names() : List[String]` | The names of the built-in styles. |
| `kesplot.Style.isComponent` | `Style.isComponent(name : String) : Bool` | Whether the name is that of a style layer. Case does not matter, and `_` or a space counts as `-`. |
| `kesplot.Style.applyComponent` | `Style.applyComponent(base : Style, component : String) : Style` | applyComponent applies one named style layer over another. Later layers win, matching matplotlib's style composition. |
| `kesplot.Style.normalizeName` | `Style.normalizeName(name : String) : String` | The name as styles are looked up: in lower case, with `-` in place of `_` and spaces. |
| `kesplot.Style.byName` | `Style.byName(name : String) : Style or Error` | byName builds a style from one or more layers separated by '+'. |
| `kesplot.Style.isKnown` | `Style.isKnown(name : String) : Bool` | Whether `byName` finds a style with this name. |
| `kesplot.Style.named` | `Style.named(name : String) : Style` | The style with this name, or the standard one when there is none. `byName` gives an Error instead. |
| `kesplot.Style.standard` | `Style.standard() : Style` | The style that a figure has when you choose none. |
| `kesplot.Style.classic` | `Style.classic() : Style` | A style: the classic Matplotlib look. |
| `kesplot.Style.ggplot` | `Style.ggplot() : Style` | A style: the look of ggplot2. |
| `kesplot.Style.seaborn` | `Style.seaborn() : Style` | A style: the seaborn look. |
| `kesplot.Style.seabornWhiteGrid` | `Style.seabornWhiteGrid() : Style` | A style: the seaborn look with a white background and a grid. |
| `kesplot.Style.bmh` | `Style.bmh() : Style` | A style: the look of the book Bayesian Methods for Hackers. |
| `kesplot.Style.dark` | `Style.dark() : Style` | A style: a dark background. |
| `kesplot.Style.fiveThirtyEight` | `Style.fiveThirtyEight() : Style` | A style: the look of FiveThirtyEight charts. |
| `kesplot.Style.grayscale` | `Style.grayscale() : Style` | A style: shades of grey only. |
| `kesplot.Style.solarize` | `Style.solarize() : Style` | A style: the Solarized Light colours. |
| `kesplot.Style.minimal` | `Style.minimal() : Style` | A style: few lines and little decoration. |
| `kesplot.Style.science` | `Style.science() : Style` | A style: the look of scientific papers. |
| `kesplot.Style.ieee` | `Style.ieee() : Style` | A style: the look of IEEE papers. |
| `kesplot.Style.nature` | `Style.nature() : Style` | A style: the look of Nature papers. |
| `kesplot.Style.scienceIeee` | `Style.scienceIeee() : Style` | A style: `science` with `ieee` on top. |
| `kesplot.Style.scienceNature` | `Style.scienceNature() : Style` | A style: `science` with `nature` on top. |
| `kesplot.Style.scienceGrid` | `Style.scienceGrid() : Style` | A style: `science` with a grid. |
| `kesplot.Style.scienceScatter` | `Style.scienceScatter() : Style` | A style: `science` for scatter plots. |
| `kesplot.Style.scienceBright` | `Style.scienceBright() : Style` | A style: `science` with the bright colours. |
| `kesplot.Style.scienceVibrant` | `Style.scienceVibrant() : Style` | A style: `science` with the vibrant colours. |
| `kesplot.Style.scienceMuted` | `Style.scienceMuted() : Style` | A style: `science` with the muted colours. |
| `kesplot.Style.scienceHighVis` | `Style.scienceHighVis() : Style` | A style: `science` with the high-visibility colours. |
| `kesplot.Style.scienceHighContrast` | `Style.scienceHighContrast() : Style` | A style: `science` with the high-contrast colours. |
| `kesplot.Style.scienceLight` | `Style.scienceLight() : Style` | A style: `science` with the light colours. |
| `kesplot.Style.scienceRetro` | `Style.scienceRetro() : Style` | A style: `science` with the retro colours. |
| `kesplot.Style.notebook` | `Style.notebook() : Style` | A style: larger text and lines for a notebook. |
| `kesplot.version` | `std.kesplot.version() : String` | The name and version of the library. |
| `kesplot.backendReport` | `std.kesplot.backendReport() : String with Effects` | Reports the external tools the raster, PDF and TeX paths need. |

### Svg

| Member | Signature | What it does |
|---|---|---|
| `kesplot.Svg.add` | `Svg.add(text : String) : void` | Adds an element to the SVG. |
| `kesplot.Svg.text` | `Svg.text() : String` | The SVG element for text. |

### Line2D

| Member | Signature | What it does |
|---|---|---|
| `kesplot.Line2D.copy` | `Line2D.copy() : Line2D` | A copy with the same contents. |

### Points

| Member | Signature | What it does |
|---|---|---|
| `kesplot.Points.copy` | `Points.copy() : Points` | A copy with the same contents. |

### Bars

| Member | Signature | What it does |
|---|---|---|
| `kesplot.Bars.copy` | `Bars.copy() : Bars` | A copy with the same contents. |

### Band

| Member | Signature | What it does |
|---|---|---|
| `kesplot.Band.copy` | `Band.copy() : Band` | A copy with the same contents. |

### ErrorBars

| Member | Signature | What it does |
|---|---|---|
| `kesplot.ErrorBars.copy` | `ErrorBars.copy() : ErrorBars` | A copy with the same contents. |

### BoxPlot

| Member | Signature | What it does |
|---|---|---|
| `kesplot.BoxPlot.copy` | `BoxPlot.copy() : BoxPlot` | A copy with the same contents. |

### Guide

| Member | Signature | What it does |
|---|---|---|
| `kesplot.Guide.copy` | `Guide.copy() : Guide` | A copy with the same contents. |

### Contour

| Member | Signature | What it does |
|---|---|---|
| `kesplot.Contour.copy` | `Contour.copy() : Contour` | A copy with the same contents. |

### Heatmap

| Member | Signature | What it does |
|---|---|---|
| `kesplot.Heatmap.copy` | `Heatmap.copy() : Heatmap` | A copy with the same contents. |

### Pie

| Member | Signature | What it does |
|---|---|---|
| `kesplot.Pie.copy` | `Pie.copy() : Pie` | A copy with the same contents. |

### Annotation

| Member | Signature | What it does |
|---|---|---|
| `kesplot.Annotation.copy` | `Annotation.copy() : Annotation` | A copy with the same contents. |

### TextMark

| Member | Signature | What it does |
|---|---|---|
| `kesplot.TextMark.copy` | `TextMark.copy() : TextMark` | A copy with the same contents. |

### LegendItem

| Member | Signature | What it does |
|---|---|---|
| `kesplot.LegendItem.copy` | `LegendItem.copy() : LegendItem` | A copy with the same contents. |

### Color bar

| Member | Signature | What it does |
|---|---|---|
| `kesplot.ColorBar.copy` | `ColorBar.copy() : ColorBar` | A copy with the same contents. |

### Bounds

| Member | Signature | What it does |
|---|---|---|
| `kesplot.Bounds.include` | `Bounds.include(x : double) : void` | Widens the bounds to hold a value. |

### Transform

| Member | Signature | What it does |
|---|---|---|
| `kesplot.Transform.px` | `Transform.px(x : double) : double` | The horizontal place of an x value in the drawing. |
| `kesplot.Transform.py` | `Transform.py(y : double) : double` | The vertical place of a y value in the drawing. |

### Axes

| Member | Signature | What it does |
|---|---|---|
| `kesplot.Axes.copy` | `Axes.copy() : Axes` | A copy with the same contents. |
| `kesplot.Axes.addLine` | `Axes.addLine(line : Line2D) : void` | Adds a line to the axes. |
| `kesplot.Axes.addPoints` | `Axes.addPoints(points : Points) : void` | Adds point markers to the axes. |
| `kesplot.Axes.addBars` | `Axes.addBars(bars : Bars) : void` | Adds bars to the axes. |
| `kesplot.Axes.addBand` | `Axes.addBand(band : Band) : void` | Adds a filled band between two lines to the axes. |
| `kesplot.Axes.addErrorBars` | `Axes.addErrorBars(errors : ErrorBars) : void` | Adds error bars to the axes. |
| `kesplot.Axes.addBox` | `Axes.addBox(box : BoxPlot) : void` | Adds one box of a box plot to the axes. |
| `kesplot.Axes.addGuide` | `Axes.addGuide(guide : Guide) : void` | Adds a horizontal or vertical guide line to the axes. |
| `kesplot.Axes.addContour` | `Axes.addContour(contour : Contour) : void` | Adds contour lines to the axes. |
| `kesplot.Axes.addHeatmap` | `Axes.addHeatmap(map : Heatmap) : void` | Adds a heat map to the axes. |
| `kesplot.Axes.addPie` | `Axes.addPie(pie : Pie) : void` | Adds a pie chart to the axes. |
| `kesplot.Axes.addText` | `Axes.addText(text : TextMark) : void` | Adds a text to the axes. |
| `kesplot.Axes.addAnnotation` | `Axes.addAnnotation(annotation : Annotation) : void` | Adds a text with an arrow to the axes. |
| `kesplot.Axes.addLegendItem` | `Axes.addLegendItem(item : LegendItem) : void` | Adds one entry to the legend. |
| `kesplot.Axes.categories` | `Axes.categories(labels : List[String]) : List[double]` | categories maps labels to stable integer positions, adding new labels. |
| `kesplot.Axes.categoriesY` | `Axes.categoriesY(labels : List[String]) : List[double]` | The position of each label on the y axis. A new label gets the next free one. |

### Figure

| Member | Signature | What it does |
|---|---|---|
| `kesplot.Figure.panelCount` | `Figure.panelCount() : Int` | How many panels the figure has. |
| `kesplot.Figure.panelRows` | `Figure.panelRows() : Int` | How many rows of panels the figure has. |
| `kesplot.Figure.panelColumns` | `Figure.panelColumns() : Int` | How many columns of panels the figure has. |
| `kesplot.Figure.currentPanel` | `Figure.currentPanel() : Int` | The index of the panel that the next calls draw in. The first is 0, and they count row by row. |
| `kesplot.Figure.subplots` | `Figure.subplots(rows : Int, cols : Int) : void` | Divides the figure into a grid of empty panels and chooses the first. It removes what was drawn before, and a small figure grows to make room. |
| `kesplot.Figure.panel` | `Figure.panel(index : Int) : void` | Chooses the panel that the next calls draw in, counted from 0, row by row. An index outside the grid changes nothing. |
| `kesplot.Figure.nextPanel` | `Figure.nextPanel() : void` | Chooses the next panel. After the last one comes the first. |
| `kesplot.Figure.figureTitleText` | `Figure.figureTitleText(text : String, size : double) : void` | Sets the title above all panels. Without a size it is a little larger than the text. |
| `kesplot.Figure.size` | `Figure.size(width : double, height : double) : void` | Sets the width and height of the figure in inches. Each is at least 1. |
| `kesplot.Figure.useStyle` | `Figure.useStyle(next : Style) : void` | Draws the figure in this style. |
| `kesplot.Figure.useStyleName` | `Figure.useStyleName(name : String) : void or Error` | Draws the figure in the style with this name, such as "ggplot" or "science+ieee". An unknown name is an Error. |
| `kesplot.Figure.useTheme` | `Figure.useTheme(name : String) : void or Error` | Draws the figure in the style with this name, such as "ggplot" or "science+ieee". An unknown name is an Error. |
| `kesplot.Figure.styleName` | `Figure.styleName() : String` | The name of the figure's style. |
| `kesplot.Figure.margins` | `Figure.margins(left : double, right : double, bottom : double, top : double) : void` | Sets where the plots begin and end, as parts of the figure's width and height from 0 to 1. |
| `kesplot.Figure.spacing` | `Figure.spacing(wSpace : double, hSpace : double) : void` | Sets the space between panels: `wSpace` between columns and `hSpace` between rows. |
| `kesplot.Figure.tightLayout` | `Figure.tightLayout() : void` | Does nothing, because every figure already fits its labels. It is here for code that comes from Matplotlib. |
| `kesplot.Figure.title` | `Figure.title(text : String) : void` | Sets the title of the current panel. |
| `kesplot.Figure.xLabel` | `Figure.xLabel(text : String) : void` | Sets the label of the x axis. |
| `kesplot.Figure.yLabel` | `Figure.yLabel(text : String) : void` | Sets the label of the y axis. |
| `kesplot.Figure.xScale` | `Figure.xScale(scale : String) : void` | Sets the scale of the x axis: "linear" or "log". |
| `kesplot.Figure.yScale` | `Figure.yScale(scale : String) : void` | Sets the scale of the y axis: "linear" or "log". |
| `kesplot.Figure.xLimits` | `Figure.xLimits(low : double, high : double) : void` | Sets where the x axis begins and ends. A low end above the high one reverses the axis. |
| `kesplot.Figure.yLimits` | `Figure.yLimits(low : double, high : double) : void` | Sets where the y axis begins and ends. A low end above the high one reverses the axis. |
| `kesplot.Figure.xAuto` | `Figure.xAuto() : void` | Lets the data choose the limits of the x axis again. |
| `kesplot.Figure.invertX` | `Figure.invertX() : void` | Reverses the x axis, or turns it back. |
| `kesplot.Figure.invertY` | `Figure.invertY() : void` | Reverses the y axis, or turns it back. |
| `kesplot.Figure.yAuto` | `Figure.yAuto() : void` | Lets the data choose the limits of the y axis again. |
| `kesplot.Figure.xTickRotation` | `Figure.xTickRotation(degrees : double) : void` | Turns the labels of the x ticks by this many degrees. |
| `kesplot.Figure.aspect` | `Figure.aspect(value : String) : void` | Sets the aspect of the panel, such as "equal" for the same scale on both axes. |
| `kesplot.Figure.xTicks` | `Figure.xTicks(positions : List[double]) : void` | Sets the ticks of the x axis: their positions, their labels or both. Labels alone stand at 0, 1, 2 and so on. |
| `kesplot.Figure.xTicks` | `Figure.xTicks(positions : List[double], labels : List[String]) : void` | Sets the ticks of the x axis: their positions, their labels or both. Labels alone stand at 0, 1, 2 and so on. |
| `kesplot.Figure.xTicks` | `Figure.xTicks(labels : List[String]) : void` | Sets the ticks of the x axis: their positions, their labels or both. Labels alone stand at 0, 1, 2 and so on. |
| `kesplot.Figure.yTicks` | `Figure.yTicks(positions : List[double]) : void` | Sets the ticks of the y axis: their positions, their labels or both. Labels alone stand at 0, 1, 2 and so on. |
| `kesplot.Figure.yTicks` | `Figure.yTicks(positions : List[double], labels : List[String]) : void` | Sets the ticks of the y axis: their positions, their labels or both. Labels alone stand at 0, 1, 2 and so on. |
| `kesplot.Figure.yTicks` | `Figure.yTicks(labels : List[String]) : void` | Sets the ticks of the y axis: their positions, their labels or both. Labels alone stand at 0, 1, 2 and so on. |
| `kesplot.Figure.grid` | `Figure.grid(enabled : Bool) : void` | Shows or hides the grid. `axis` chooses "x", "y" or both. |
| `kesplot.Figure.grid` | `Figure.grid(enabled : Bool, axis : String) : void` | Shows or hides the grid. `axis` chooses "x", "y" or both. |
| `kesplot.Figure.minorGrid` | `Figure.minorGrid(enabled : Bool) : void` | Shows or hides the grid lines between the ticks. |
| `kesplot.Figure.hideSpines` | `Figure.hideSpines() : void` | Hides the four lines around the panel. |
| `kesplot.Figure.spines` | `Figure.spines(top : Bool, right : Bool, left : Bool, bottom : Bool) : void` | Chooses which of the four lines around the panel are shown. |
| `kesplot.Figure.legend` | `Figure.legend() : void` | Shows the legend, if you like at a position and with a title. |
| `kesplot.Figure.legend` | `Figure.legend(position : String) : void` | Shows the legend, if you like at a position and with a title. |
| `kesplot.Figure.legend` | `Figure.legend(position : String, title : String) : void` | Shows the legend, if you like at a position and with a title. |
| `kesplot.Figure.legendTitle` | `Figure.legendTitle(title : String) : void` | Sets the title of the legend. |
| `kesplot.Figure.legendColumns` | `Figure.legendColumns(columns : Int) : void` | Sets how many columns the legend has. 0 lets the figure choose. |
| `kesplot.Figure.legendFrame` | `Figure.legendFrame(enabled : Bool) : void` | Shows or hides the frame of the legend. |
| `kesplot.Figure.colors` | `Figure.colors(values : List[String]) : void` | Sets the colours that new plots take in turn. |
| `kesplot.Figure.fontFamily` | `Figure.fontFamily(family : String, kind : String) : void` | Sets the font family of the figure. `kind` is "serif", "sans" or "mono". |
| `kesplot.Figure.fontSize` | `Figure.fontSize(size : double) : void` | Sets the font size of the figure. The title above the panels follows it. |
| `kesplot.Figure.addLineValues` | `Figure.addLineValues(xs : List[double], ys : List[double], xLabels : List[String], label : String, color : String, lineWidth : double, lineStyle : String, marker : String, markerSize : double, alpha : double, step : String) : void` | Adds a line from plain lists. `plot` is the usual way. |
| `kesplot.Figure.plot` | `Figure.plot(y : List[double], label : String, color : String, lineWidth : double, lineStyle : String, marker : String, markerSize : double, alpha : double, step : String) : void` | Draws a line through the values. Without `x` they stand at 0, 1, 2 and so on. A list of series draws one line each, and a DataFrame draws its columns. |
| `kesplot.Figure.plot` | `Figure.plot(y : List[Int], label : String, color : String, lineWidth : double, lineStyle : String, marker : String, markerSize : double, alpha : double, step : String) : void` | Draws a line through the values. Without `x` they stand at 0, 1, 2 and so on. A list of series draws one line each, and a DataFrame draws its columns. |
| `kesplot.Figure.plot` | `Figure.plot(x : List[double], y : List[double], label : String, color : String, lineWidth : double, lineStyle : String, marker : String, markerSize : double, alpha : double, step : String) : void` | Draws a line through the values. Without `x` they stand at 0, 1, 2 and so on. A list of series draws one line each, and a DataFrame draws its columns. |
| `kesplot.Figure.plot` | `Figure.plot(x : List[Int], y : List[double], label : String, color : String, lineWidth : double, lineStyle : String, marker : String, markerSize : double, alpha : double, step : String) : void` | Draws a line through the values. Without `x` they stand at 0, 1, 2 and so on. A list of series draws one line each, and a DataFrame draws its columns. |
| `kesplot.Figure.plot` | `Figure.plot(x : List[double], y : List[Int], label : String, color : String, lineWidth : double, lineStyle : String, marker : String, markerSize : double, alpha : double, step : String) : void` | Draws a line through the values. Without `x` they stand at 0, 1, 2 and so on. A list of series draws one line each, and a DataFrame draws its columns. |
| `kesplot.Figure.plot` | `Figure.plot(x : List[Int], y : List[Int], label : String, color : String, lineWidth : double, lineStyle : String, marker : String, markerSize : double, alpha : double, step : String) : void` | Draws a line through the values. Without `x` they stand at 0, 1, 2 and so on. A list of series draws one line each, and a DataFrame draws its columns. |
| `kesplot.Figure.plot` | `Figure.plot(x : List[String], y : List[double], label : String, color : String, lineWidth : double, lineStyle : String, marker : String, markerSize : double, alpha : double, step : String) : void` | Draws a line through the values. Without `x` they stand at 0, 1, 2 and so on. A list of series draws one line each, and a DataFrame draws its columns. |
| `kesplot.Figure.plot` | `Figure.plot(x : List[String], y : List[Int], label : String, color : String, lineWidth : double, lineStyle : String, marker : String, markerSize : double, alpha : double, step : String) : void` | Draws a line through the values. Without `x` they stand at 0, 1, 2 and so on. A list of series draws one line each, and a DataFrame draws its columns. |
| `kesplot.Figure.step` | `Figure.step(x : List[double], y : List[double], where : String, label : String, color : String, lineWidth : double, lineStyle : String, marker : String, markerSize : double, alpha : double) : void` | Draws a line that goes in steps. `where` tells on which side of a point the step is. |
| `kesplot.Figure.step` | `Figure.step(x : List[Int], y : List[double], where : String, label : String, color : String, lineWidth : double, lineStyle : String, marker : String, markerSize : double, alpha : double) : void` | Draws a line that goes in steps. `where` tells on which side of a point the step is. |
| `kesplot.Figure.plotSeries` | `Figure.plotSeries(series : Series, label : String, color : String, lineWidth : double, lineStyle : String, marker : String, markerSize : double, alpha : double, step : String) : void` | Draws a Series as a line. |
| `kesplot.Figure.addScatterValues` | `Figure.addScatterValues(xs : List[double], ys : List[double], xLabels : List[String], colors : List[String], sizes : List[double], label : String, color : String, marker : String, markerSize : double, alpha : double, edgeColor : String, edgeWidth : double) : void` | Adds points from plain lists. `scatter` is the usual way. |
| `kesplot.Figure.scatter` | `Figure.scatter(x : List[double], y : List[double], label : String, color : String, marker : String, markerSize : double, alpha : double, edgeColor : String, edgeWidth : double) : void` | Draws a point for each pair of values, or for each row of a DataFrame. |
| `kesplot.Figure.scatter` | `Figure.scatter(x : List[Int], y : List[double], label : String, color : String, marker : String, markerSize : double, alpha : double, edgeColor : String, edgeWidth : double) : void` | Draws a point for each pair of values, or for each row of a DataFrame. |
| `kesplot.Figure.scatter` | `Figure.scatter(x : List[double], y : List[Int], label : String, color : String, marker : String, markerSize : double, alpha : double, edgeColor : String, edgeWidth : double) : void` | Draws a point for each pair of values, or for each row of a DataFrame. |
| `kesplot.Figure.scatter` | `Figure.scatter(x : List[Int], y : List[Int], label : String, color : String, marker : String, markerSize : double, alpha : double, edgeColor : String, edgeWidth : double) : void` | Draws a point for each pair of values, or for each row of a DataFrame. |
| `kesplot.Figure.scatter` | `Figure.scatter(x : List[String], y : List[double], label : String, color : String, marker : String, markerSize : double, alpha : double, edgeColor : String, edgeWidth : double) : void` | Draws a point for each pair of values, or for each row of a DataFrame. |
| `kesplot.Figure.scatter` | `Figure.scatter(x : List[double], y : List[double], sizes : List[double], label : String, color : String, marker : String, alpha : double, edgeColor : String, edgeWidth : double) : void` | Draws a point for each pair of values, or for each row of a DataFrame. |
| `kesplot.Figure.scatterSeries` | `Figure.scatterSeries(series : Series, label : String, color : String, marker : String, markerSize : double, alpha : double) : void` | Draws a point for each value of a Series. |
| `kesplot.Figure.addBarsValues` | `Figure.addBarsValues(positions : List[double], heights : List[double], bases : List[double], offset : double, width : double, horizontal : Bool, label : String, color : String, alpha : double, edgeColor : String, edgeWidth : double) : void` | Adds bars from plain lists. `bar` is the usual way. |
| `kesplot.Figure.bar` | `Figure.bar(labels : List[String], values : List[double], width : double, label : String, color : String, alpha : double, edgeColor : String, edgeWidth : double, offset : double) : void` | Draws a vertical bar for each value, at labels or at positions. A DataFrame draws its columns. |
| `kesplot.Figure.bar` | `Figure.bar(labels : List[String], values : List[Int], width : double, label : String, color : String, alpha : double, edgeColor : String, edgeWidth : double, offset : double) : void` | Draws a vertical bar for each value, at labels or at positions. A DataFrame draws its columns. |
| `kesplot.Figure.bar` | `Figure.bar(positions : List[double], values : List[double], width : double, label : String, color : String, alpha : double, edgeColor : String, edgeWidth : double, offset : double) : void` | Draws a vertical bar for each value, at labels or at positions. A DataFrame draws its columns. |
| `kesplot.Figure.bar` | `Figure.bar(positions : List[Int], values : List[double], width : double, label : String, color : String, alpha : double, edgeColor : String, edgeWidth : double, offset : double) : void` | Draws a vertical bar for each value, at labels or at positions. A DataFrame draws its columns. |
| `kesplot.Figure.barH` | `Figure.barH(labels : List[String], values : List[double], width : double, label : String, color : String, alpha : double, edgeColor : String, edgeWidth : double, offset : double) : void` | Draws a horizontal bar for each value, at labels or at positions. |
| `kesplot.Figure.barH` | `Figure.barH(labels : List[String], values : List[Int], width : double, label : String, color : String, alpha : double, edgeColor : String, edgeWidth : double, offset : double) : void` | Draws a horizontal bar for each value, at labels or at positions. |
| `kesplot.Figure.addBandValues` | `Figure.addBandValues(xs : List[double], lower : List[double], upper : List[double], xLabels : List[String], label : String, color : String, alpha : double, edgeColor : String, edgeWidth : double, lineStyle : String) : void` | Adds a filled band from plain lists. `fillBetween` is the usual way. |
| `kesplot.Figure.fillBetween` | `Figure.fillBetween(x : List[double], lower : List[double], upper : List[double], label : String, color : String, alpha : double, edgeColor : String, edgeWidth : double, lineStyle : String) : void` | Fills the area between a lower and an upper line. |
| `kesplot.Figure.fillBetween` | `Figure.fillBetween(x : List[Int], lower : List[double], upper : List[double], label : String, color : String, alpha : double, edgeColor : String, edgeWidth : double, lineStyle : String) : void` | Fills the area between a lower and an upper line. |
| `kesplot.Figure.fillBetween` | `Figure.fillBetween(x : List[double], lower : List[Int], upper : List[Int], label : String, color : String, alpha : double, edgeColor : String, edgeWidth : double, lineStyle : String) : void` | Fills the area between a lower and an upper line. |
| `kesplot.Figure.area` | `Figure.area(x : List[double], y : List[double], base : double, label : String, color : String, alpha : double, edgeColor : String, edgeWidth : double) : void` | Fills the area between a line and `base`. |
| `kesplot.Figure.area` | `Figure.area(x : List[Int], y : List[double], base : double, label : String, color : String, alpha : double, edgeColor : String, edgeWidth : double) : void` | Fills the area between a line and `base`. |
| `kesplot.Figure.plotErrorValues` | `Figure.plotErrorValues(xs : List[double], ys : List[double], yLow : List[double], yHigh : List[double], xLow : List[double], xHigh : List[double], xLabels : List[String], label : String, color : String, width : double, capSize : double, marker : String, markerSize : double, alpha : double) : void` | Adds points with error bars from plain lists. `errorBar` is the usual way. |
| `kesplot.Figure.errorBar` | `Figure.errorBar(x : List[double], y : List[double], yErr : List[double], label : String, color : String, width : double, capSize : double, marker : String, markerSize : double, alpha : double) : void` | Draws points with vertical error bars. Give one error for both sides, or the low and the high one. |
| `kesplot.Figure.errorBar` | `Figure.errorBar(x : List[Int], y : List[double], yErr : List[double], label : String, color : String, width : double, capSize : double, marker : String, markerSize : double, alpha : double) : void` | Draws points with vertical error bars. Give one error for both sides, or the low and the high one. |
| `kesplot.Figure.errorBar` | `Figure.errorBar(x : List[double], y : List[double], low : List[double], high : List[double], label : String, color : String, width : double, capSize : double, marker : String, markerSize : double, alpha : double) : void` | Draws points with vertical error bars. Give one error for both sides, or the low and the high one. |
| `kesplot.Figure.errorBarSeries` | `Figure.errorBarSeries(series : Series, yErr : List[double], label : String, color : String, width : double, marker : String, markerSize : double) : void` | Draws a Series as points with error bars. |
| `kesplot.Figure.stem` | `Figure.stem(x : List[double], y : List[double], base : double, label : String, color : String, width : double, marker : String, markerSize : double, alpha : double) : void` | Draws a thin line from `base` to each value, with a marker on its end. |
| `kesplot.Figure.stem` | `Figure.stem(x : List[Int], y : List[double], base : double, label : String, color : String, width : double, marker : String, markerSize : double, alpha : double) : void` | Draws a thin line from `base` to each value, with a marker on its end. |
| `kesplot.Figure.hist` | `Figure.hist(values : List[double], bins : Int, density : Bool, cumulative : Bool, histType : String, label : String, color : String, alpha : double, edgeColor : String, edgeWidth : double) : void` | Draws a histogram. Give the number of bins or the edges between them. `density` scales it to an area of 1, and `cumulative` adds up the bins. |
| `kesplot.Figure.hist` | `Figure.hist(values : List[Int], bins : Int, density : Bool, cumulative : Bool, histType : String, label : String, color : String, alpha : double, edgeColor : String, edgeWidth : double) : void` | Draws a histogram. Give the number of bins or the edges between them. `density` scales it to an area of 1, and `cumulative` adds up the bins. |
| `kesplot.Figure.hist` | `Figure.hist(values : List[double], edges : List[double], density : Bool, cumulative : Bool, histType : String, label : String, color : String, alpha : double, edgeColor : String, edgeWidth : double) : void` | Draws a histogram. Give the number of bins or the edges between them. `density` scales it to an area of 1, and `cumulative` adds up the bins. |
| `kesplot.Figure.histSeries` | `Figure.histSeries(series : Series, bins : Int, density : Bool, cumulative : Bool, histType : String, label : String, color : String, alpha : double) : void` | Draws a histogram of a Series. |
| `kesplot.Figure.box` | `Figure.box(values : List[double], label : String, color : String, width : double) : void` | Draws one box of a box plot: the quartiles, the median and the whiskers of the values. |
| `kesplot.Figure.box` | `Figure.box(values : List[Int], label : String, color : String, width : double) : void` | Draws one box of a box plot: the quartiles, the median and the whiskers of the values. |
| `kesplot.Figure.boxPlot` | `Figure.boxPlot(groups : List[List[double]], labels : List[String], color : String, width : double) : void` | Draws one box for each group of values. |
| `kesplot.Figure.boxSeries` | `Figure.boxSeries(series : Series, label : String, color : String, width : double) : void` | Draws a box for the values of a Series. |
| `kesplot.Figure.heatmap` | `Figure.heatmap(matrix : List[List[double]], rowLabels : List[String], colLabels : List[String], cMap : String, colorBar : Bool, colorBarLabel : String, grid : Bool) : void` | Draws a matrix as coloured cells, with a colour bar if you like. |
| `kesplot.Figure.heatmapScaled` | `Figure.heatmapScaled(matrix : List[List[double]], rowLabels : List[String], colLabels : List[String], cMap : String, vmin : double, vmax : double, colorBar : Bool, colorBarLabel : String) : void` | Draws a heat map whose colours go from `vmin` to `vmax`. |
| `kesplot.Figure.imShow` | `Figure.imShow(matrix : List[List[double]], cMap : String, colorBar : Bool) : void` | Draws a matrix as an image. It is a heat map without labels. |
| `kesplot.Figure.pie` | `Figure.pie(values : List[double], labels : List[String], colors : List[String], startAngle : double, explode : List[double], donut : double, autoPercent : Bool, labelDistance : double, showLabels : Bool, edgeColor : String, edgeWidth : double) : void` | Draws a pie chart. `donut` cuts out the middle, and `explode` moves slices outwards. |
| `kesplot.Figure.pie` | `Figure.pie(values : List[Int], labels : List[String], colors : List[String], startAngle : double, explode : List[double], donut : double, autoPercent : Bool, showLabels : Bool) : void` | Draws a pie chart. `donut` cuts out the middle, and `explode` moves slices outwards. |
| `kesplot.Figure.text` | `Figure.text(x : double, y : double, content : String, color : String, size : double, align : String, rotation : double, weight : String, coordinate : String, family : String, alpha : double) : void` | Writes a text at a place in the panel, in the units of the data unless `coordinate` says otherwise. |
| `kesplot.Figure.textAxes` | `Figure.textAxes(x : double, y : double, content : String, color : String, size : double, align : String, rotation : double, weight : String, family : String, alpha : double) : void` | Writes a text at a place in the panel, where (0, 0) is the lower left corner and (1, 1) the upper right one. |
| `kesplot.Figure.toSvgFallback` | `Figure.toSvgFallback() : String` | The figure as SVG, without TeX or any other program. |
| `kesplot.Figure.toSvg` | `Figure.toSvg() : String or Error with Effects` | The figure as SVG. Formulas are set with TeX when it is installed. |
| `kesplot.Figure.toSvgTex` | `Figure.toSvgTex() : String or Error with Effects` | The figure as SVG. Formulas are set with TeX when it is installed. |
| `kesplot.Figure.toHtml` | `Figure.toHtml() : String or Error with Effects` | The figure as a piece of HTML, for a page that you have already. |
| `kesplot.Figure.toHtmlPage` | `Figure.toHtmlPage() : String or Error with Effects` | The figure as a complete web page. |
| `kesplot.Figure.html` | `Figure.html() : String with Effects` | The notebook display must return one String, so an unavailable TeX installation falls back to the Unicode preview instead of failing the cell. |
| `kesplot.Figure.text` | `Figure.text() : String` | Writes a text at a place in the panel, in the units of the data unless `coordinate` says otherwise. |
| `kesplot.Figure.save` | `Figure.save(path : String, dpi : Int) : void or Error with Effects` | Writes the figure to a file. The name chooses the format: .svg, .html, .png, .jpg, .pdf or .ps. `dpi` sets the dots per inch of an image. |
| `kesplot.Figure.plotFrame` | `Figure.plotFrame(frame : DataFrame, x : String, y : List[String], kind : String, colors : List[String], labels : List[String], alpha : double, lineWidth : double, marker : String, stacked : Bool, edgeColor : String, edgeWidth : double) : void or Error` | Draws the columns of a DataFrame. `kind` chooses the plot, such as "line" or "bar". Without `y` it takes every numeric column. |
| `kesplot.Figure.plotFrame` | `Figure.plotFrame(frame : DataFrame, x : String, y : String, kind : String, colors : List[String], labels : List[String], alpha : double, lineWidth : double, marker : String, stacked : Bool, edgeColor : String, edgeWidth : double) : void or Error` | Draws the columns of a DataFrame. `kind` chooses the plot, such as "line" or "bar". Without `y` it takes every numeric column. |
| `kesplot.Figure.barFrame` | `Figure.barFrame(frame : DataFrame, x : String, y : List[String], stacked : Bool, horizontal : Bool, colors : List[String], labels : List[String], alpha : double) : void or Error` | Draws the columns of a DataFrame as vertical bars, side by side or stacked. |
| `kesplot.Figure.barFrame` | `Figure.barFrame(frame : DataFrame, x : String, y : String, stacked : Bool, horizontal : Bool, colors : List[String], labels : List[String], alpha : double) : void or Error` | Draws the columns of a DataFrame as vertical bars, side by side or stacked. |
| `kesplot.Figure.barHFrame` | `Figure.barHFrame(frame : DataFrame, x : String, y : List[String], stacked : Bool, colors : List[String], labels : List[String]) : void or Error` | Draws the columns of a DataFrame as horizontal bars, side by side or stacked. |
| `kesplot.Figure.areaFrame` | `Figure.areaFrame(frame : DataFrame, x : String, y : List[String], colors : List[String], labels : List[String], alpha : double) : void or Error` | Draws the columns of a DataFrame as filled areas. |
| `kesplot.Figure.stepFrame` | `Figure.stepFrame(frame : DataFrame, x : String, y : List[String], colors : List[String], labels : List[String]) : void or Error` | Draws the columns of a DataFrame as lines that go in steps. |
| `kesplot.Figure.scatterFrame` | `Figure.scatterFrame(frame : DataFrame, x : String, y : String, colorBy : String, sizeBy : String, marker : String, markerSize : double, alpha : double, label : String, cMap : String) : void or Error` | Draws a point for each row of a DataFrame. `colorBy` and `sizeBy` name the columns for the colour and the size. |
| `kesplot.Figure.histFrame` | `Figure.histFrame(frame : DataFrame, columns : List[String], bins : Int, density : Bool, cumulative : Bool, histType : String, labels : List[String], colors : List[String], alpha : double) : void or Error` | Draws a histogram of one column of a DataFrame, or of several. |
| `kesplot.Figure.histFrame` | `Figure.histFrame(frame : DataFrame, column : String, bins : Int, density : Bool, cumulative : Bool, histType : String, labels : List[String], colors : List[String], alpha : double) : void or Error` | Draws a histogram of one column of a DataFrame, or of several. |
| `kesplot.Figure.boxFrame` | `Figure.boxFrame(frame : DataFrame, columns : List[String], labels : List[String], color : String, width : double) : void or Error` | Draws a box for each of the columns of a DataFrame. |
| `kesplot.Figure.heatmapFrame` | `Figure.heatmapFrame(frame : DataFrame, columns : List[String], cMap : String, colorBar : Bool, colorBarLabel : String) : void or Error` | Draws the numbers of a DataFrame as a heat map. |
| `kesplot.Figure.pieFrame` | `Figure.pieFrame(frame : DataFrame, values : String, labels : String, colors : List[String], startAngle : double, donut : double, autoPercent : Bool) : void or Error` | Draws a pie chart of one column of a DataFrame. `labels` names the column with the names of the slices. |
| `kesplot.Figure.lineSeries` | `Figure.lineSeries(series : Series, label : String, color : String) : void` | Draws a Series as a line. |
| `kesplot.Figure.hLine` | `Figure.hLine(y : double, label : String, color : String, width : double, lineStyle : String, alpha : double) : void` | Draws a horizontal line across the panel at a y value. |
| `kesplot.Figure.vLine` | `Figure.vLine(x : double, label : String, color : String, width : double, lineStyle : String, alpha : double) : void` | Draws a vertical line across the panel at an x value. |
| `kesplot.Figure.axHLine` | `Figure.axHLine(y : double, label : String, color : String, width : double, lineStyle : String, alpha : double) : void` | Draws a horizontal line across the panel at a y value. |
| `kesplot.Figure.axVLine` | `Figure.axVLine(x : double, label : String, color : String, width : double, lineStyle : String, alpha : double) : void` | Draws a vertical line across the panel at an x value. |
| `kesplot.Figure.hLines` | `Figure.hLines(values : List[double], label : String, color : String, width : double, lineStyle : String, alpha : double) : void` | Draws a horizontal line across the panel at each of several y values. |
| `kesplot.Figure.vLines` | `Figure.vLines(values : List[double], label : String, color : String, width : double, lineStyle : String, alpha : double) : void` | Draws a vertical line across the panel at each of several x values. |
| `kesplot.Figure.stackPlot` | `Figure.stackPlot(x : List[double], series : List[List[double]], labels : List[String], colors : List[String], alpha : double, lineWidth : double) : void` | Draws areas on top of each other, one for each series. |
| `kesplot.Figure.stackPlotFrame` | `Figure.stackPlotFrame(frame : DataFrame, x : String, y : List[String], labels : List[String], colors : List[String], alpha : double) : void or Error` | Draws the columns of a DataFrame as areas on top of each other. |
| `kesplot.Figure.panelLabel` | `Figure.panelLabel(text : String) : void` | Writes a bold label above the upper left corner of the panel, such as "a" or "b". |
| `kesplot.Figure.cLabel` | `Figure.cLabel(text : String) : void` | Writes a bold label above the upper left corner of the panel, such as "a" or "b". |
| `kesplot.Figure.errorBarXY` | `Figure.errorBarXY(x : List[double], y : List[double], xErr : List[double], yErr : List[double], label : String, color : String, width : double, capSize : double, marker : String, markerSize : double, alpha : double) : void` | Draws points with error bars in both directions. |
| `kesplot.Figure.barH` | `Figure.barH(positions : List[double], values : List[double], width : double, label : String, color : String, alpha : double, edgeColor : String, edgeWidth : double) : void` | Draws a horizontal bar for each value, at labels or at positions. |
| `kesplot.Figure.barH` | `Figure.barH(positions : List[Int], values : List[double], width : double, label : String, color : String, alpha : double, edgeColor : String, edgeWidth : double) : void` | Draws a horizontal bar for each value, at labels or at positions. |
| `kesplot.Figure.plot` | `Figure.plot(x : List[double], series : List[List[double]], labels : List[String], colors : List[String]) : void` | Draws a line through the values. Without `x` they stand at 0, 1, 2 and so on. A list of series draws one line each, and a DataFrame draws its columns. |
| `kesplot.Figure.plot` | `Figure.plot(series : List[List[double]], labels : List[String], colors : List[String]) : void` | Draws a line through the values. Without `x` they stand at 0, 1, 2 and so on. A list of series draws one line each, and a DataFrame draws its columns. |
| `kesplot.Figure.contour` | `Figure.contour(matrix : List[List[double]], levels : Int, cMap : String, lineWidth : double, rowLabels : List[String], colLabels : List[String], colorBar : Bool, colorBarLabel : String) : void` | Draws lines of equal height over a matrix. Give the number of levels or the levels themselves. |
| `kesplot.Figure.contour` | `Figure.contour(matrix : List[List[double]], levels : List[double], cMap : String, lineWidth : double, rowLabels : List[String], colLabels : List[String], colorBar : Bool, colorBarLabel : String) : void` | Draws lines of equal height over a matrix. Give the number of levels or the levels themselves. |
| `kesplot.Figure.contourFrame` | `Figure.contourFrame(frame : DataFrame, columns : List[String], levels : Int, cMap : String, lineWidth : double, colorBar : Bool, colorBarLabel : String) : void or Error` | Draws lines of equal height over the numbers of a DataFrame. |
| `kesplot.Figure.annotate` | `Figure.annotate(text : String, xyX : double, xyY : double, textX : double, textY : double, color : String, size : double, align : String, weight : String, arrowColor : String, arrowWidth : double, alpha : double) : void` | Writes a text at `textX`, `textY`, with an arrow that points at `xyX`, `xyY`. |
| `kesplot.Figure.arrow` | `Figure.arrow(x1 : double, y1 : double, x2 : double, y2 : double, color : String, width : double, alpha : double) : void` | Draws an arrow that points at `x1`, `y1` and begins at `x2`, `y2`. |
| `kesplot.Figure.plot` | `Figure.plot(frame : DataFrame, x : String, y : List[String], kind : String, colors : List[String], labels : List[String], alpha : double, lineWidth : double, marker : String, stacked : Bool) : void or Error` | Draws a line through the values. Without `x` they stand at 0, 1, 2 and so on. A list of series draws one line each, and a DataFrame draws its columns. |
| `kesplot.Figure.plot` | `Figure.plot(frame : DataFrame, x : String, y : String, kind : String, colors : List[String], labels : List[String], alpha : double, lineWidth : double, marker : String, stacked : Bool) : void or Error` | Draws a line through the values. Without `x` they stand at 0, 1, 2 and so on. A list of series draws one line each, and a DataFrame draws its columns. |
| `kesplot.Figure.bar` | `Figure.bar(frame : DataFrame, x : String, y : List[String], stacked : Bool, horizontal : Bool, colors : List[String], labels : List[String], alpha : double) : void or Error` | Draws a vertical bar for each value, at labels or at positions. A DataFrame draws its columns. |
| `kesplot.Figure.bar` | `Figure.bar(frame : DataFrame, x : String, y : String, stacked : Bool, horizontal : Bool, colors : List[String], labels : List[String], alpha : double) : void or Error` | Draws a vertical bar for each value, at labels or at positions. A DataFrame draws its columns. |
| `kesplot.Figure.scatter` | `Figure.scatter(frame : DataFrame, x : String, y : String, colorBy : String, sizeBy : String, marker : String, markerSize : double, alpha : double, label : String, cMap : String) : void or Error` | Draws a point for each pair of values, or for each row of a DataFrame. |
| `kesplot.Figure.hist` | `Figure.hist(frame : DataFrame, columns : List[String], bins : Int, density : Bool, cumulative : Bool, histType : String, labels : List[String], colors : List[String], alpha : double) : void or Error` | Draws a histogram. Give the number of bins or the edges between them. `density` scales it to an area of 1, and `cumulative` adds up the bins. |
| `kesplot.Figure.hist` | `Figure.hist(frame : DataFrame, column : String, bins : Int, density : Bool, cumulative : Bool, histType : String, labels : List[String], colors : List[String], alpha : double) : void or Error` | Draws a histogram. Give the number of bins or the edges between them. `density` scales it to an area of 1, and `cumulative` adds up the bins. |
| `kesplot.Figure.pie` | `Figure.pie(frame : DataFrame, values : String, labels : String, colors : List[String], startAngle : double, donut : double, autoPercent : Bool) : void or Error` | Draws a pie chart. `donut` cuts out the middle, and `explode` moves slices outwards. |
| `kesplot.Figure.saveFig` | `Figure.saveFig(path : String, dpi : Int) : void or Error with Effects` | The same as `save`, under the name that Matplotlib uses. |
| `kesplot.Figure.supTitle` | `Figure.supTitle(text : String, size : double) : void` | Sets the title above all panels. Without a size it is a little larger than the text. |
