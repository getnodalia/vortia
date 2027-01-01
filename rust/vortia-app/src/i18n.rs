//! The language of the interface: English, Spanish from the tables below, and the other
//! languages of the Nodalia suite from `i18n/<code>.tsv` (English, a tab, the translation).
//!
//! The English text is the key, as in gettext: `tr("Run the case")` is that same text in
//! English and its Spanish line in Spanish. Text the table does not know comes back as it
//! was, so a missing line is an English label, never an empty one. The language is one
//! process-wide switch, read by every widget on each frame, so changing it in the
//! Preferences takes effect at once; only the menu bar the desktop owns (the global menu)
//! keeps the language it was built with until the next start.

use std::collections::HashMap;
use std::sync::OnceLock;
use std::sync::atomic::{AtomicU8, Ordering};

/// What the user chose in the Preferences.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Choice {
    /// The language of the system, English when it is not one the app has.
    #[default]
    System,
    Fixed(Lang),
}

impl Choice {
    pub fn key(self) -> &'static str {
        match self {
            Choice::System => "system",
            Choice::Fixed(lang) => lang.code(),
        }
    }

    pub fn from_key(key: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|c| c.key() == key)
    }

    /// The language to speak: the choice itself, or the system's for [`Choice::System`].
    pub fn resolve(self, system: Option<&str>) -> Lang {
        match self {
            Choice::Fixed(lang) => lang,
            Choice::System => system.map_or(Lang::En, from_tag),
        }
    }

    /// The label in the Preferences; each language is named in itself.
    pub fn label(self) -> &'static str {
        match self {
            Choice::System => tr("Follow the system"),
            Choice::Fixed(lang) => lang.name(),
        }
    }
}

/// One row for each language of the suite: the code the preferences file and the shared
/// Nodalia crates use (`pt-br`, `zh-hans`), and the language's own name.
macro_rules! languages {
    ($($lang:ident $code:literal $name:literal),+ $(,)?) => {
        #[derive(Clone, Copy, Debug, PartialEq, Eq)]
        pub enum Lang {
            $($lang),+
        }

        impl Lang {
            pub const ALL: [Lang; Choice::ALL.len() - 1] = [$(Lang::$lang),+];

            /// The language's own name.
            pub fn name(self) -> &'static str {
                match self {
                    $(Lang::$lang => $name),+
                }
            }

            pub fn code(self) -> &'static str {
                match self {
                    $(Lang::$lang => $code),+
                }
            }
        }

        impl Choice {
            /// "Follow the system", then every language.
            pub const ALL: [Choice; [$($code),+].len() + 1] =
                [Choice::System, $(Choice::Fixed(Lang::$lang)),+];
        }
    };
}

languages! {
    En "en" "English",
    Es "es" "Español",
    Ar "ar" "العربية",
    Bg "bg" "Български",
    Bs "bs" "Bosanski",
    Cs "cs" "Čeština",
    Da "da" "Dansk",
    De "de" "Deutsch",
    Fi "fi" "Suomi",
    Fr "fr" "Français",
    He "he" "עברית",
    Hu "hu" "Magyar",
    Id "id" "Bahasa Indonesia",
    It "it" "Italiano",
    Ja "ja" "日本語",
    Ka "ka" "ქართული",
    Ko "ko" "한국어",
    Nb "nb" "Norsk bokmål",
    Nl "nl" "Nederlands",
    Pl "pl" "Polski",
    PtBr "pt-br" "Português (Brasil)",
    Ro "ro" "Română",
    Ru "ru" "Русский",
    Sr "sr" "Српски",
    Sv "sv" "Svenska",
    Tr "tr" "Türkçe",
    Uk "uk" "Українська",
    Vi "vi" "Tiếng Việt",
    ZhHans "zh-hans" "简体中文",
    ZhHant "zh-hant" "繁體中文",
}

impl Lang {
    /// The catalog of a language that has one: English is the source and Spanish is [`ES`].
    fn catalog_text(self) -> &'static str {
        match self {
            Lang::En | Lang::Es => "",
            Lang::Ar => include_str!("i18n/ar.tsv"),
            Lang::Bg => include_str!("i18n/bg.tsv"),
            Lang::Bs => include_str!("i18n/bs.tsv"),
            Lang::Cs => include_str!("i18n/cs.tsv"),
            Lang::Da => include_str!("i18n/da.tsv"),
            Lang::De => include_str!("i18n/de.tsv"),
            Lang::Fi => include_str!("i18n/fi.tsv"),
            Lang::Fr => include_str!("i18n/fr.tsv"),
            Lang::He => include_str!("i18n/he.tsv"),
            Lang::Hu => include_str!("i18n/hu.tsv"),
            Lang::Id => include_str!("i18n/id.tsv"),
            Lang::It => include_str!("i18n/it.tsv"),
            Lang::Ja => include_str!("i18n/ja.tsv"),
            Lang::Ka => include_str!("i18n/ka.tsv"),
            Lang::Ko => include_str!("i18n/ko.tsv"),
            Lang::Nb => include_str!("i18n/nb.tsv"),
            Lang::Nl => include_str!("i18n/nl.tsv"),
            Lang::Pl => include_str!("i18n/pl.tsv"),
            Lang::PtBr => include_str!("i18n/pt-br.tsv"),
            Lang::Ro => include_str!("i18n/ro.tsv"),
            Lang::Ru => include_str!("i18n/ru.tsv"),
            Lang::Sr => include_str!("i18n/sr.tsv"),
            Lang::Sv => include_str!("i18n/sv.tsv"),
            Lang::Tr => include_str!("i18n/tr.tsv"),
            Lang::Uk => include_str!("i18n/uk.tsv"),
            Lang::Vi => include_str!("i18n/vi.tsv"),
            Lang::ZhHans => include_str!("i18n/zh-hans.tsv"),
            Lang::ZhHant => include_str!("i18n/zh-hant.tsv"),
        }
    }
}

/// The language a locale tag (`de`, `pt_BR.UTF-8`, `zh-Hant-TW`) names; English when the app has none.
fn from_tag(tag: &str) -> Lang {
    let tag = tag.split(':').next().unwrap_or_default();
    let tag = tag.trim().to_ascii_lowercase();
    let mut parts = tag.split(['-', '_', '.', '@']);
    match parts.next().unwrap_or_default() {
        "es" => Lang::Es,
        "ar" => Lang::Ar,
        "bg" => Lang::Bg,
        "bs" => Lang::Bs,
        "cs" => Lang::Cs,
        "da" => Lang::Da,
        "de" => Lang::De,
        "fi" => Lang::Fi,
        "fr" => Lang::Fr,
        "hu" => Lang::Hu,
        "it" => Lang::It,
        "ja" => Lang::Ja,
        "ka" => Lang::Ka,
        "ko" => Lang::Ko,
        "nl" => Lang::Nl,
        "pl" => Lang::Pl,
        "ro" => Lang::Ro,
        "ru" => Lang::Ru,
        "sr" => Lang::Sr,
        "sv" => Lang::Sv,
        "tr" => Lang::Tr,
        "uk" => Lang::Uk,
        "vi" => Lang::Vi,
        "nb" | "nn" | "no" => Lang::Nb,
        "he" | "iw" => Lang::He,
        "id" | "in" => Lang::Id,
        "pt" => Lang::PtBr,
        "zh" => {
            let rest: Vec<&str> = parts.collect();
            let has = |t: &str| rest.contains(&t);
            if has("hant") || (!has("hans") && (has("tw") || has("hk") || has("mo"))) {
                Lang::ZhHant
            } else {
                Lang::ZhHans
            }
        }
        _ => Lang::En,
    }
}

static CURRENT: AtomicU8 = AtomicU8::new(0);

/// The language of the system as the environment names it (`es_ES.UTF-8`).
pub fn system_tag() -> Option<String> {
    ["LC_ALL", "LC_MESSAGES", "LANGUAGE", "LANG"]
        .into_iter()
        .filter_map(|name| std::env::var(name).ok())
        .find(|value| !value.is_empty() && value != "C" && value != "POSIX")
}

pub fn set(lang: Lang) {
    let index = Lang::ALL.iter().position(|&l| l == lang).unwrap_or(0);
    CURRENT.store(u8::try_from(index).unwrap_or(0), Ordering::Relaxed);
}

pub fn current() -> Lang {
    let index = usize::from(CURRENT.load(Ordering::Relaxed));
    Lang::ALL.get(index).copied().unwrap_or(Lang::En)
}

/// Makes the language of a choice the current one.
pub fn apply(choice: Choice) {
    set(choice.resolve(system_tag().as_deref()));
}

/// The text in the current language.
pub fn tr(english: &'static str) -> &'static str {
    translate(current(), english)
}

/// A line with `{}` holes, translated and then filled in order: `trf("Saved to {}.", &[&path])`.
pub fn trf(english: &'static str, args: &[&dyn std::fmt::Display]) -> String {
    let mut out = String::new();
    let mut args = args.iter();
    let mut rest = tr(english);
    while let Some(at) = rest.find("{}") {
        out.push_str(rest.get(..at).unwrap_or_default());
        if let Some(arg) = args.next() {
            out.push_str(&arg.to_string());
        }
        rest = rest.get(at + 2..).unwrap_or_default();
    }
    out.push_str(rest);
    out
}

/// The text in a language, without touching the process-wide one.
pub fn translate(lang: Lang, english: &'static str) -> &'static str {
    match lang {
        Lang::En => english,
        Lang::Es => spanish().get(english).copied().unwrap_or(english),
        other => catalog(other).get(english).copied().unwrap_or(english),
    }
}

/// A catalog's rows, read once.
fn catalog(lang: Lang) -> &'static HashMap<&'static str, &'static str> {
    static CATALOGS: [OnceLock<HashMap<&str, &str>>; Lang::ALL.len()] =
        [const { OnceLock::new() }; Lang::ALL.len()];
    static EMPTY: OnceLock<HashMap<&str, &str>> = OnceLock::new();
    let index = Lang::ALL.iter().position(|&l| l == lang).unwrap_or(0);
    CATALOGS.get(index).unwrap_or(&EMPTY).get_or_init(|| {
        lang.catalog_text()
            .lines()
            .filter_map(|l| l.split_once('\t'))
            .collect()
    })
}

fn spanish() -> &'static HashMap<&'static str, &'static str> {
    static TABLE: OnceLock<HashMap<&'static str, &'static str>> = OnceLock::new();
    TABLE.get_or_init(|| {
        ES.iter()
            .chain(crate::toolbox_es::ES_TOOLS.iter())
            .chain(crate::structures_es::ES_STRUCTURES.iter())
            .chain(crate::heat_es::ES_HEAT.iter())
            .chain(crate::stress_es::ES_STRESS.iter())
            .chain(crate::solids_es::ES_SOLIDS.iter())
            .chain(crate::seismic_es::ES_SEISMIC.iter())
            .copied()
            .collect()
    })
}

/// English → Spanish. The wording follows the other Nodalia apps ("Caso", "Ejecutar").
pub const ES: &[(&str, &str)] = &[
    ("AI assistant", "Asistente de IA"),
    (
        "AI provider, model and API key",
        "Proveedor de IA, modelo y clave de API",
    ),
    ("Your own agents over MCP", "Tus propios agentes por MCP"),
    (
        "The assistant is not available here.",
        "El asistente no está disponible aquí.",
    ),
    ("Look through the calculators", "Mirar las calculadoras"),
    ("Calculate: {}", "Calcular: {}"),
    (
        "Build and solve a structure",
        "Montar y resolver una estructura",
    ),
    ("Analyse the structure", "Analizar la estructura"),
    (
        "Set up the heat study of a plate",
        "Preparar el estudio térmico de una placa",
    ),
    (
        "Set up the stress study of a plate",
        "Preparar el estudio de tensiones de una placa",
    ),
    (
        "Set up the study of a solid",
        "Preparar el estudio de un sólido",
    ),
    (
        "Read the results of the study",
        "Leer los resultados del estudio",
    ),
    ("Create the flow case {}", "Crear el caso de flujo {}"),
    ("Look at the cases there are", "Mirar los casos que hay"),
    ("Open the case {}", "Abrir el caso {}"),
    ("Read the case", "Leer el caso"),
    ("Read {}", "Leer {}"),
    ("Change {}", "Cambiar {}"),
    (
        "Read the results of the case",
        "Leer los resultados del caso",
    ),
    ("Look at the screen", "Mirar la pantalla"),
    (
        "Size a 6 m steel beam that carries 12 kN/m and check its deflection",
        "Dimensiona una viga de acero de 6 m que soporta 12 kN/m y comprueba su flecha",
    ),
    (
        "Find the stress around a 20 mm hole in a plate pulled with 50 kN",
        "Calcula la tensión alrededor de un agujero de 20 mm en una placa traccionada con 50 kN",
    ),
    (
        "Work out the lift and the drag of a NACA 2412 at 5 degrees",
        "Calcula la sustentación y la resistencia de un NACA 2412 a 5 grados",
    ),
    (
        "Design a converging-diverging nozzle for Mach 2",
        "Diseña una tobera convergente-divergente para Mach 2",
    ),
    (
        "It was changed after the assistant worked on it, so it stays as it is.",
        "Se ha cambiado después de que el asistente trabajara en ello, así que se queda como está.",
    ),
    (
        "Supports and loads are the deck's. Drag to turn, Shift-drag to slide, scroll to zoom.",
        "Los apoyos y las cargas son los del archivo. Arrastra para girar, Mayús y arrastra para desplazar, rueda para acercar.",
    ),
    (
        "An Abaqus or CalculiX .inp deck",
        "Un archivo .inp de Abaqus o CalculiX",
    ),
    ("Held displacements", "Desplazamientos impuestos"),
    ("Forces on nodes", "Fuerzas en nudos"),
    ("Potential flow", "Flujo potencial"),
    ("Pressures on faces", "Presiones en caras"),
    (
        "Supports, loads and materials come from the deck and are not edited here.",
        "Los apoyos, las cargas y los materiales vienen del archivo y no se editan aquí.",
    ),
    ("Back to the block", "Volver al bloque"),
    ("Turbulent (RANS)", "Turbulento (RANS)"),
    ("Units of the deck", "Unidades del archivo"),
    ("Combined", "Combinado"),
    ("peak", "pico"),
    ("Combined peak", "Pico combinado"),
    ("largest movement", "mayor movimiento"),
    ("enlarged", "ampliado"),
    (
        "Response spectrum: acceleration (g) against period",
        "Espectro de respuesta: aceleración (g) frente al periodo",
    ),
    (
        "The dots are the modes of the structure.",
        "Los puntos son los modos de la estructura.",
    ),
    ("Ground motion", "Movimiento del suelo"),
    ("Peak response", "Respuesta máxima"),
    ("Modes", "Modos"),
    ("Ground type", "Tipo de terreno"),
    ("Spectrum", "Espectro"),
    ("Direction", "Dirección"),
    ("Ground acceleration", "Aceleración del terreno"),
    ("Behaviour factor q", "Coeficiente de comportamiento q"),
    ("Combination", "Combinación"),
    ("Base shear", "Cortante en la base"),
    ("Share of the weight", "Parte del peso"),
    ("Mass in the modes", "Masa en los modos"),
    ("Mass of the structure", "Masa de la estructura"),
    ("Seismic", "Sismo"),
    ("Second order", "Segundo orden"),
    ("Buckling mode", "Modo de pandeo"),
    ("load factor", "factor de carga"),
    ("Buckling load factors", "Factores de carga de pandeo"),
    (
        "The loads of the model times the load factor buckle the structure. A load factor under 10 means the second-order effects matter; the Second order switch shows them.",
        "Las cargas del modelo por el factor de carga hacen pandear la estructura. Un factor menor que 10 indica que los efectos de segundo orden importan; el interruptor Segundo orden los muestra.",
    ),
    ("Width", "Ancho"),
    ("Depth", "Canto"),
    ("Temperature", "Temperatura"),
    ("Heat", "Calor"),
    ("Fluids", "Fluidos"),
    ("Solving…", "Resolviendo…"),
    (
        "Drag the hole to move it. Pick a line to give it a condition.",
        "Arrastra el agujero para moverlo. Elige una línea para darle una condición.",
    ),
    (
        "Pick a line to give it a condition.",
        "Elige una línea para darle una condición.",
    ),
    ("Loop", "Repetir"),
    ("Once", "Una vez"),
    ("Plate", "Placa"),
    ("Hole", "Agujero"),
    ("Half side", "Medio lado"),
    ("Specific heat", "Calor específico"),
    ("Heat source", "Fuente de calor"),
    ("Boundary lines", "Líneas de contorno"),
    (
        "Pick a line here or on the drawing to change its condition.",
        "Elige una línea aquí o en el dibujo para cambiar su condición.",
    ),
    ("Condition", "Condición"),
    ("Heat flux in", "Flujo de calor entrante"),
    ("Coefficient h", "Coeficiente h"),
    ("Ambient", "Ambiente"),
    ("Analysis", "Análisis"),
    ("Steady", "Estacionario"),
    ("In time", "En el tiempo"),
    ("Initial", "Inicial"),
    ("Duration", "Duración"),
    ("Steps", "Pasos"),
    ("Lowest", "Mínima"),
    ("Highest", "Máxima"),
    ("Iterations", "Iteraciones"),
    ("Heat into the plate", "Calor que entra en la placa"),
    ("Generated", "Generado"),
    ("Imbalance", "Desequilibrio"),
    ("Duplicate case", "Duplicar caso"),
    (
        "'{}' is not a case: it has no system/controlDict.",
        "'{}' no es un caso: no tiene system/controlDict.",
    ),
    ("Copy of the case opened: {}", "Copia del caso abierta: {}"),
    ("Open a case first.", "Abre primero un caso."),
    (
        "The case has no folder name.",
        "El caso no tiene nombre de carpeta.",
    ),
    (
        "There are too many copies of this case.",
        "Hay demasiadas copias de este caso.",
    ),
    (
        "The case could not be copied: {}",
        "No se pudo copiar el caso: {}",
    ),
    ("Save picture", "Guardar imagen"),
    (
        "The picture could not be taken.",
        "No se pudo tomar la imagen.",
    ),
    ("General", "General"),
    ("Search settings", "Buscar ajustes"),
    ("No setting matches", "Ningún ajuste coincide"),
    ("Units and precision", "Unidades y precisión"),
    ("View", "Vista"),
    ("Performance", "Rendimiento"),
    ("Updates", "Actualizaciones"),
    ("Rainbow", "Arcoíris"),
    ("Viridis", "Viridis"),
    ("Greys", "Grises"),
    ("Interface language", "Idioma de la interfaz"),
    (
        "The menu bar the desktop owns changes language at the next start.",
        "La barra de menús que gestiona el escritorio cambia de idioma en el próximo arranque.",
    ),
    ("Cases", "Casos"),
    (
        "Open the last case when Vortia starts",
        "Abrir el último caso al iniciar Vortia",
    ),
    ("Theme", "Tema"),
    ("Size", "Tamaño"),
    ("Interface size", "Tamaño de la interfaz"),
    (
        "Scales the text and the controls of the whole window",
        "Escala el texto y los controles de toda la ventana",
    ),
    ("Numbers", "Números"),
    ("Significant digits", "Cifras significativas"),
    ("Units", "Unidades"),
    (
        "A case is kept and shown in metres, kilograms, seconds, kelvin and pascals",
        "Un caso se guarda y se muestra en metros, kilogramos, segundos, kelvin y pascales",
    ),
    ("Interface", "Interfaz"),
    ("Files", "Archivos"),
    ("Navigation", "Navegación"),
    ("Playback", "Reproducción"),
    ("Clear", "Limpiar"),
    (
        "Looks for a new release in the background",
        "Busca una versión nueva en segundo plano",
    ),
    (
        "Look for a new version now",
        "Buscar ahora una versión nueva",
    ),
    (
        "Light, dark or the desktop's own",
        "Claro, oscuro o el del escritorio",
    ),
    ("High contrast", "Alto contraste"),
    (
        "Stronger borders and text for low vision",
        "Bordes y texto más marcados para baja visión",
    ),
    ("Reduce motion", "Reducir el movimiento"),
    (
        "Turns off the animations of the interface",
        "Quita las animaciones de la interfaz",
    ),
    (
        "If it was moved or deleted, Home shows instead",
        "Si se movió o se borró, se muestra Inicio",
    ),
    ("Recent cases kept", "Casos recientes que se guardan"),
    (
        "How many cases and studies Home and the File menu list",
        "Cuántos casos y estudios muestran Inicio y el menú Archivo",
    ),
    ("Forget the recent cases", "Olvidar los casos recientes"),
    (
        "Home shows the last result or the piece; made in the background and kept on disk",
        "Inicio muestra el último resultado o la pieza; se crean en segundo plano y se guardan en disco",
    ),
    (
        "Pictures of the recent cases",
        "Imágenes de los casos recientes",
    ),
    (
        "{} on disk; they are made again when needed",
        "{} en disco; se vuelven a crear cuando hacen falta",
    ),
    ("Delete the saved pictures", "Borrar las imágenes guardadas"),
    (
        "The colours of the low values go to the high ones",
        "Los colores de los valores bajos pasan a los altos",
    ),
    ("Reverse the colour scale", "Invertir la escala de colores"),
    (
        "Each view can still show or hide them",
        "Cada vista puede mostrarlas u ocultarlas después",
    ),
    (
        "How far a drag turns a 3-D view",
        "Cuánto gira una vista 3D al arrastrar",
    ),
    (
        "The language Vortia speaks.",
        "El idioma en que habla Vortia.",
    ),
    (
        "How the window looks and how big it is.",
        "El aspecto y el tamaño de la ventana.",
    ),
    (
        "What opens at start and what Home remembers.",
        "Qué se abre al arrancar y qué recuerda Inicio.",
    ),
    ("The keys that do things.", "Las teclas que hacen cosas."),
    (
        "How you hear about new versions.",
        "Cómo te enteras de las versiones nuevas.",
    ),
    (
        "How fields and meshes are drawn.",
        "Cómo se dibujan los campos y las mallas.",
    ),
    (
        "How the mouse and the trackpad move a view.",
        "Cómo mueven una vista el ratón y el panel táctil.",
    ),
    (
        "How a run plays over time.",
        "Cómo se reproduce un cálculo en el tiempo.",
    ),
    ("How numbers are written.", "Cómo se escriben los números."),
    (
        "How much of the machine a run may use.",
        "Cuánto del equipo puede usar un cálculo.",
    ),
    (
        "The provider, the permissions and access for other programs.",
        "El proveedor, los permisos y el acceso para otros programas.",
    ),
    ("Stronger", "Reforzado"),
    ("Usual", "Normal"),
    ("Still", "Quieta"),
    ("Animated", "Animada"),
    ("The last case", "El último caso"),
    ("With edges", "Con aristas"),
    ("Without edges", "Sin aristas"),
    ("Moves away", "Se aleja"),
    ("Comes closer", "Se acerca"),
    ("Starts over", "Vuelve a empezar"),
    ("Stops at the end", "Se para al final"),
    ("Turning speed", "Velocidad de giro"),
    (
        "How much a notch of the mouse wheel zooms",
        "Cuánto amplía cada paso de la rueda del ratón",
    ),
    ("Wheel zoom speed", "Velocidad del zoom con la rueda"),
    (
        "Rolling the wheel forward moves away instead of closer",
        "Girar la rueda hacia delante aleja en vez de acercar",
    ),
    ("Reverse the wheel zoom", "Invertir el zoom con la rueda"),
    (
        "The speed the runs opened from now on start playing at",
        "La velocidad con la que empiezan los cálculos que abras desde ahora",
    ),
    ("Playback speed", "Velocidad de reproducción"),
    (
        "The runs opened from now on start over when they reach the end",
        "Los cálculos que abras desde ahora vuelven a empezar al llegar al final",
    ),
    ("Play in a loop", "Reproducir en bucle"),
    ("Studies", "Estudios"),
    ("New study", "Estudio nuevo"),
    ("Study", "Estudio"),
    (
        "File picker unavailable.",
        "El selector de archivos no está disponible.",
    ),
    (
        "The study was saved, but not its DXF: {}",
        "El estudio se guardó, pero su DXF no: {}",
    ),
    (
        "The study was not saved: {}",
        "No se ha guardado el estudio: {}",
    ),
    (
        "The study did not open: {}",
        "No se ha podido abrir el estudio: {}",
    ),
    ("Blank drawing", "Dibujo en blanco"),
    (
        "Start from a rectangle and change its sides",
        "Parte de un rectángulo y cambia sus lados",
    ),
    (
        "A plate with a round hole",
        "Una placa con un agujero redondo",
    ),
    ("A corner piece", "Una pieza en escuadra"),
    (
        "Draw the outline line by line",
        "Dibuja el contorno línea a línea",
    ),
    (
        "Beams, frames and trusses in a plane",
        "Vigas, pórticos y celosías en un plano",
    ),
    ("Frames in three dimensions", "Pórticos en tres dimensiones"),
    ("Trim", "Recortar"),
    ("Extend", "Alargar"),
    (
        "Click the piece of an edge to cut away.",
        "Pulsa el trozo de arista que quieres quitar.",
    ),
    (
        "Click a line near the end to carry on.",
        "Pulsa una línea cerca del extremo que quieres alargar.",
    ),
    ("Select", "Seleccionar"),
    ("Arc, 3 points", "Arco por 3 puntos"),
    ("Circle, 3 points", "Círculo por 3 puntos"),
    ("Offset", "Desfase"),
    ("Copy", "Copiar"),
    ("Rotate", "Girar"),
    ("Scale", "Escalar"),
    ("Mirror", "Simetría"),
    ("Array", "Matriz"),
    ("Polar array", "Matriz circular"),
    (
        "Click a point the arc passes through.",
        "Haz clic en un punto por el que pase el arco.",
    ),
    ("Click where it ends.", "Haz clic donde termina."),
    (
        "Click a first point of the circle.",
        "Haz clic en un primer punto del círculo.",
    ),
    (
        "Click a second point of the circle.",
        "Haz clic en un segundo punto del círculo.",
    ),
    (
        "Click a third point of the circle.",
        "Haz clic en un tercer punto del círculo.",
    ),
    (
        "Click the side the parallel goes on.",
        "Haz clic en el lado donde va la paralela.",
    ),
    (
        "Select edges, then click a base point.",
        "Selecciona aristas y haz clic en un punto base.",
    ),
    (
        "Click where the base point goes.",
        "Haz clic donde va el punto base.",
    ),
    (
        "Select edges, then click the centre.",
        "Selecciona aristas y haz clic en el centro.",
    ),
    (
        "Click a reference point, or type the degrees.",
        "Haz clic en un punto de referencia, o escribe los grados.",
    ),
    (
        "Click where the reference point turns to.",
        "Haz clic hacia donde gira el punto de referencia.",
    ),
    (
        "Click a reference point, or type the factor.",
        "Haz clic en un punto de referencia, o escribe el factor.",
    ),
    (
        "Click where the reference point goes.",
        "Haz clic donde va el punto de referencia.",
    ),
    (
        "Select edges, then click a point of the mirror line.",
        "Selecciona aristas y haz clic en un punto del eje de simetría.",
    ),
    (
        "Click a second point of the mirror line.",
        "Haz clic en un segundo punto del eje de simetría.",
    ),
    (
        "Select edges, then click the drawing to repeat them.",
        "Selecciona aristas y haz clic en el dibujo para repetirlas.",
    ),
    (
        "Select edges, then click the centre of the circle.",
        "Selecciona aristas y haz clic en el centro del círculo.",
    ),
    (
        "The three points are in a line.",
        "Los tres puntos están alineados.",
    ),
    ("Draw something first.", "Dibuja algo primero."),
    ("Select the edges first.", "Selecciona antes las aristas."),
    ("Lasso select", "Selección con lazo"),
    ("Rectangle from the centre", "Rectángulo desde el centro"),
    ("Rectangle, 3 points", "Rectángulo por 3 puntos"),
    ("Tangent arc", "Arco tangente"),
    ("Break", "Partir"),
    (
        "Click or drag: rightwards takes what is inside, leftwards what it touches.",
        "Clic o arrastra: a la derecha coge lo de dentro; a la izquierda, lo que toca.",
    ),
    (
        "Drag an outline around the edges to pick.",
        "Arrastra un contorno alrededor de las aristas.",
    ),
    ("Click the centre.", "Haz clic en el centro."),
    (
        "Click where a side starts.",
        "Haz clic donde empieza un lado.",
    ),
    (
        "Click where that side ends.",
        "Haz clic donde termina ese lado.",
    ),
    (
        "Click how far the other side reaches.",
        "Haz clic hasta donde llega el otro lado.",
    ),
    (
        "Click the end of a line or an arc.",
        "Haz clic en el extremo de una línea o un arco.",
    ),
    (
        "Click an edge where it is to be cut.",
        "Haz clic en una arista por donde cortarla.",
    ),
    (
        "Start at the end of a line or an arc.",
        "Empieza en el extremo de una línea o un arco.",
    ),
    (
        "Click an edge to break it.",
        "Haz clic en una arista para partirla.",
    ),
    ("Discard changes", "Descartar cambios"),
    ("Edit in CAD", "Editar en CAD"),
    (
        "Click on a point or an edge.",
        "Haz clic en un punto o una arista.",
    ),
    (
        "Click a line, an arc, a circle, or the first point.",
        "Haz clic en una línea, un arco, un círculo o el primer punto.",
    ),
    ("Transform", "Transformar"),
    ("Columns", "Columnas"),
    ("Rows", "Filas"),
    ("Step x", "Paso en x"),
    ("Step y", "Paso en y"),
    ("Copies", "Copias"),
    ("Object snap", "Referencia a objetos"),
    ("Ortho", "Orto"),
    ("Command or x,y", "Orden o x,y"),
    ("Not a command: {}", "No es una orden: {}"),
    ("Type a point as x,y.", "Escribe un punto como x,y."),
    ("Intersection", "Intersección"),
    ("Midpoint", "Punto medio"),
    ("Quadrant", "Cuadrante"),
    ("Study in…", "Estudiar en…"),
    ("Colour scale", "Escala de color"),
    (
        "Viridis and Greys also read in black and white",
        "Viridis y Grises se leen también en blanco y negro",
    ),
    (
        "Draw the cell edges when a mesh opens",
        "Dibujar las aristas de las celdas al abrir una malla",
    ),
    ("Threads for a run", "Hilos de una ejecución"),
    (
        "Changes how long the next runs take, never their answer",
        "Cambia lo que tardan los próximos cálculos, nunca su resultado",
    ),
    (
        "Look for a new version when Vortia starts",
        "Buscar una versión nueva al iniciar Vortia",
    ),
    ("{} on the list", "{} en la lista"),
    (
        "On the labels of the colour scale: {}, {}, {}.",
        "En las etiquetas de la escala de color: {}, {}, {}.",
    ),
    ("All ({})", "Todos ({})"),
    ("About Vortia", "Acerca de Vortia"),
    ("Report a problem", "Informar de un problema"),
    ("Airfoil", "Perfil aerodinámico"),
    (
        "A NACA 4-digit airfoil in a stream at any angle of attack, on a C-grid Vortia meshes itself: turbulent, incompressible, steady (simpleFoam) with Spalart–Allmaras or k-ω SST. Lift, drag and moment coefficients and the Cp curve come out of `vortia airfoil`. The NACA 0012 at Reynolds 6·10⁶ by default.",
        "Un perfil NACA de 4 cifras en una corriente con cualquier ángulo de ataque, en una malla en C que Vortia genera por sí mismo: turbulento, incompresible, estacionario (simpleFoam) con Spalart–Allmaras o k-ω SST. Los coeficientes de sustentación, resistencia y momento y la curva de Cp salen de `vortia airfoil`. El NACA 0012 a Reynolds 6·10⁶ por defecto.",
    ),
    ("Turbulence model", "Modelo de turbulencia"),
    ("NACA profile", "Perfil NACA"),
    ("Angle of attack", "Ángulo de ataque"),
    ("Chord", "Cuerda"),
    ("Reynolds number", "Número de Reynolds"),
    ("Distance to the far field", "Distancia al campo lejano"),
    ("Wake length", "Longitud de la estela"),
    (
        "Cells along each surface",
        "Celdas a lo largo de cada superficie",
    ),
    ("Cells to the far field", "Celdas hasta el campo lejano"),
    ("Cells along the wake", "Celdas a lo largo de la estela"),
    ("First cell y+", "y+ de la primera celda"),
    ("Jet into the atmosphere", "Chorro a la atmósfera"),
    ("Orifice radius", "Radio del orificio"),
    ("Atmosphere length", "Longitud de la atmósfera"),
    ("Atmosphere radius", "Radio de la atmósfera"),
    ("Total pressure", "Presión total"),
    ("Total temperature", "Temperatura total"),
    ("Ambient pressure", "Presión ambiente"),
    ("Cells along the axis", "Celdas a lo largo del eje"),
    ("Cells across the orifice", "Celdas a través del orificio"),
    ("Cells outside the orifice", "Celdas fuera del orificio"),
    (
        "A straight 2D channel with the fluid coming in on the left: laminar, incompressible, steady (simpleFoam).",
        "Un canal 2D recto con el fluido entrando por la izquierda: laminar, incompresible, estacionario (simpleFoam).",
    ),
    (
        "A square box closed on every side whose top wall slides: laminar, incompressible, steady (simpleFoam). Reynolds number 100 by default, the case of Ghia et al. (1982).",
        "Una caja cuadrada cerrada por todos lados cuya tapa se desliza: laminar, incompresible, estacionario (simpleFoam). Reynolds 100 por defecto, el caso de Ghia et al. (1982).",
    ),
    (
        "A flat plate in a uniform stream with a slip wall ahead of it: laminar, incompressible, steady (simpleFoam). Reynolds number 10⁵ on the plate by default, the boundary layer Blasius solved.",
        "Una placa plana en una corriente uniforme con una pared deslizante delante: laminar, incompresible, estacionario (simpleFoam). Reynolds 10⁵ sobre la placa por defecto, la capa límite que resolvió Blasius.",
    ),
    (
        "A converging-diverging slot between two walls: compressible air, k-ω SST, steady (rhoSimpleFoam).",
        "Una ranura convergente-divergente entre dos paredes: aire compresible, k-ω SST, estacionario (rhoSimpleFoam).",
    ),
    (
        "A converging-diverging nozzle as a 5° wedge of its body of revolution: compressible air, k-ω SST, steady (rhoSimpleFoam).",
        "Una tobera convergente-divergente como una cuña de 5° de su cuerpo de revolución: aire compresible, k-ω SST, estacionario (rhoSimpleFoam).",
    ),
    (
        "A small orifice in a wall that lets air out into the open atmosphere, as a 5° wedge of the body of revolution: compressible, k-ω SST, steady (rhoSimpleFoam). The practice case of a jet at a pressure ratio of 1.18.",
        "Un orificio pequeño en una pared que deja salir el aire a la atmósfera abierta, como una cuña de 5° del cuerpo de revolución: compresible, k-ω SST, estacionario (rhoSimpleFoam). El caso de práctica de un chorro con relación de presiones 1,18.",
    ),
    (
        "A duct whose wall you dimension in a sketch: lines and arcs held by lengths, heights and radii, meshed by Vortia itself and run as a nozzle (rhoSimpleFoam). The sketch is kept in the case.",
        "Un conducto cuya pared acotas en un croquis: líneas y arcos sujetos por longitudes, alturas y radios, mallado por el propio Vortia y calculado como tobera (rhoSimpleFoam). El croquis se guarda en el caso.",
    ),
    (
        "Drop a case folder or a geometry file to open it",
        "Suelta una carpeta de caso o un archivo de geometría para abrirlo",
    ),
    (
        "Vortia does not open '{}': drop a case folder, a structure (.vor), or an STL, OBJ, PLY, glTF, STEP, DXF, Fluent or Workbench file.",
        "Vortia no abre '{}': suelta una carpeta de caso, una estructura (.vor) o un archivo STL, OBJ, PLY, glTF, STEP, DXF, Fluent o Workbench.",
    ),
    ("Structures", "Estructuras"),
    ("Examples", "Ejemplos"),
    ("Model", "Modelo"),
    ("A .vor, .bdf or .inp file", "Un archivo .vor, .bdf o .inp"),
    ("Solve", "Calcular"),
    (
        "One statement per line: node, member, support, load, section, material, mass. Units are kN, m, GPa, MPa, mm and kg. Member loads follow the member: a downward load on a beam drawn left to right is negative.",
        "Una orden por línea: node, member, support, load, section, material, mass. Las unidades son kN, m, GPa, MPa, mm y kg. Las cargas sobre una barra siguen a la barra: una carga hacia abajo sobre una viga dibujada de izquierda a derecha es negativa.",
    ),
    ("Mode", "Modo"),
    ("Natural modes", "Modos propios"),
    (
        "Only the form of a mode and its frequency mean anything: the shape is drawn enlarged, and its swing is a picture of the motion, not its speed.",
        "Solo la forma de un modo y su frecuencia significan algo: la forma se dibuja ampliada y su vaivén es una imagen del movimiento, no de su velocidad.",
    ),
    (
        "Say which file to save to.",
        "Indica en qué archivo guardar.",
    ),
    ("Space frames", "Pórticos espaciales"),
    ("Fit", "Encajar"),
    (
        "Drag to turn, Shift-drag to slide, scroll to zoom, double-click to reset.",
        "Arrastra para girar, Mayús y arrastra para desplazar, rueda para acercar, doble clic para volver.",
    ),
    (
        "A space frame starts with the line space. Nodes take x y z with y up; members may be rolled about their axis. Loads are in kN, kN/m and kN·m, along the global axes when a load says global.",
        "Un pórtico espacial empieza con la línea space. Los nodos llevan x y z con y hacia arriba; las barras pueden girarse sobre su eje. Las cargas van en kN, kN/m y kN·m, según los ejes globales cuando la carga dice global.",
    ),
    (
        "Nothing to draw yet: the model is not a structure.",
        "Aún no hay nada que dibujar: el modelo no es una estructura.",
    ),
    ("Reactions", "Reacciones"),
    ("Members", "Barras"),
    (
        "Equilibrium check passed: the loads and the reactions balance.",
        "Comprobación de equilibrio correcta: las cargas y las reacciones se compensan.",
    ),
    (
        "This model has {} nodes: it is solved when you ask, not on every keystroke.",
        "Este modelo tiene {} nodos: se calcula cuando lo pides, no con cada tecla.",
    ),
    (
        "Equilibrium check failed: {} N out of balance.",
        "Comprobación de equilibrio fallida: {} N sin equilibrar.",
    ),
    (
        "{} is larger than 4 MB: it is not a structure",
        "{} pesa más de 4 MB: no es una estructura",
    ),
    ("{} is not text", "{} no es texto"),
    ("Half section", "Media sección"),
    ("Triangles (unstructured)", "Triángulos (no estructurada)"),
    ("Cell size", "Tamaño de celda"),
    ("Symmetry plane on the axis", "Plano de simetría en el eje"),
    (
        "Cells {}  ·  Faces {}  ·  Points {}",
        "Celdas {}  ·  Caras {}  ·  Puntos {}",
    ),
    ("Boundaries: {}", "Contornos: {}"),
    (
        "The Workbench project '{}' has no Fluent case or mesh.",
        "El proyecto de Workbench «{}» no tiene ningún caso ni malla de Fluent.",
    ),
    (
        "None of the Fluent files of the Workbench project is in '{}': {}.",
        "Ninguno de los archivos de Fluent del proyecto de Workbench está en «{}»: {}.",
    ),
    (
        "A .wbpj holds no mesh or case: they are in the folder '{}', which must be next to it. Copy the whole project (or archive it from Workbench as a .wbpz). It lists {}.",
        "Un .wbpj no contiene la malla ni el caso: están en la carpeta «{}», que tiene que estar a su lado. Copia el proyecto completo (o archívalo desde Workbench como .wbpz). Contiene {}.",
    ),
    (
        "Workbench project '{}': {}",
        "Proyecto de Workbench «{}»: {}",
    ),
    ("Archived data file · {}", "Archivo de datos guardado · {}"),
    ("{}  ·  Faces {}", "{}  ·  Caras {}"),
    (
        "Drag to rotate · Double-click to fit",
        "Arrastra para girar · Doble clic para encajar",
    ),
    ("Fluent results", "Resultados de Fluent"),
    (
        "Multiple matching Fluent cases in this folder.",
        "Hay varios casos de Fluent que coinciden en esta carpeta.",
    ),
    (
        "Place the matching case '{}' beside the data file.",
        "Coloca el caso «{}» en la misma carpeta que el archivo de datos.",
    ),
    ("Workbench files", "Archivos de Workbench"),
    ("{} data files on disk", "{} archivos de datos disponibles"),
    ("{} missing references", "Referencias ausentes · {}"),
    ("Choose a mesh", "Elegir una malla"),
    ("Filter by file or folder", "Filtrar por archivo o carpeta"),
    ("{} (missing)", "{} (ausente)"),
    ("No matching files", "Sin coincidencias"),
    (
        "Read-only preview. Solver settings are not applied.",
        "Vista de solo lectura. No se aplica la configuración del cálculo.",
    ),
    (
        "Some data files could not be indexed.",
        "No se pudieron leer algunos archivos de datos.",
    ),
    ("Close geometry", "Cerrar la geometría"),
    ("Reading the geometry…", "Leyendo la geometría…"),
    ("The file could not be read.", "No se pudo leer el archivo."),
    ("{} triangles, {} vertices", "{} triángulos, {} vértices"),
    ("Size {} × {} × {}", "Tamaño {} × {} × {}"),
    ("Area {}", "Área {}"),
    ("Closed solid, volume {}", "Sólido cerrado, volumen {}"),
    (
        "Not closed: {} open edges, {} edges shared by more than two triangles",
        "No está cerrada: {} aristas abiertas, {} aristas compartidas por más de dos triángulos",
    ),
    ("{} triangles have no area", "{} triángulos no tienen área"),
    ("Title", "Título"),
    ("What happened", "Qué ha pasado"),
    ("Open on GitHub", "Abrir en GitHub"),
    (
        "Nothing is sent from here: GitHub opens with this text for you to review. The version, the system and the solver are added; no path or case name is.",
        "Desde aquí no se envía nada: GitHub se abre con este texto para que lo revises. Se añaden la versión, el sistema y el solver; nunca una ruta ni el nombre del caso.",
    ),
    (
        "The text was too long for the address: it is on the clipboard, paste it into the issue.",
        "El texto era demasiado largo para la dirección: está en el portapapeles, pégalo en la incidencia.",
    ),
    ("Analyse", "Analizar"),
    ("Appearance", "Apariencia"),
    ("Area", "Área"),
    ("Arrows", "Flechas"),
    ("Average", "Media"),
    ("Back to the case", "Volver al caso"),
    ("Boundary conditions", "Condiciones de contorno"),
    ("Calculate", "Calcular"),
    ("Case", "Caso"),
    ("Cavity", "Cavidad"),
    ("Heated enclosure", "Recinto calentado"),
    ("Heated duct", "Conducto calentado"),
    ("Size of the part", "Tamaño de la pieza"),
    ("Pieces", "Partes"),
    ("Those of the file", "Las del archivo"),
    ("One for each face", "Una por cada cara"),
    (
        "A new face begins at an angle of",
        "Una cara nueva empieza con un ángulo de",
    ),
    ("Diameter of the main pipe", "Diámetro del tubo principal"),
    ("Diameter of the side pipe", "Diámetro del tubo lateral"),
    ("Radius of the bend", "Radio de la curva"),
    ("Realizable k-ε", "k-ε realizable"),
    ("The file is", "El archivo es"),
    (
        "The space the fluid fills",
        "El espacio que llena el fluido",
    ),
    ("The solid part", "La pieza maciza"),
    (
        "Vortia finds the space inside the part and closes its openings, which have to be in flat faces.",
        "Vortia encuentra el espacio de dentro de la pieza y tapa sus bocas, que tienen que estar en caras planas.",
    ),
    ("Passage inside it", "Conducto por dentro"),
    (
        "1 is the one with the most volume. Bolt holes count as passages too.",
        "El 1 es el de más volumen. Los agujeros de los tornillos también cuentan como conductos.",
    ),
    (
        "Some holes come out through a face that is not flat, and their passages are left out: end them on a flat face in the CAD program.",
        "Algunos agujeros salen por una cara que no es plana, y sus conductos quedan fuera: haz que acaben en una cara plana en el programa de CAD.",
    ),
    (
        "Straight run before the bend",
        "Tramo recto antes de la curva",
    ),
    (
        "Straight run after the bend",
        "Tramo recto después de la curva",
    ),
    (
        "Side pipe, from the centre of the bend",
        "Tubo lateral, desde el centro de la curva",
    ),
    (
        "Start of the side pipe, below the centre",
        "Inicio del tubo lateral, por debajo del centro",
    ),
    ("Wall at a temperature", "Pared a una temperatura"),
    ("Heated wall", "Pared calentada"),
    ("Inlet", "Entrada"),
    ("Outlet", "Salida"),
    ("Symmetry plane", "Plano de simetría"),
    ("turbulence", "turbulencia"),
    (
        "Cell size away from the walls (0: automatic)",
        "Tamaño de celda lejos de las paredes (0: automático)",
    ),
    ("Most layers on the walls", "Máximo de capas en las paredes"),
    ("Temperature once mixed", "Temperatura una vez mezclado"),
    ("Mixing elbow", "Codo mezclador"),
    ("Inside a CAD file", "Dentro de un archivo CAD"),
    (
        "Two streams that mix in a pipe",
        "Dos corrientes que se mezclan en un tubo",
    ),
    ("Pipes, valves, manifolds…", "Tubos, válvulas, colectores…"),
    ("Flow out", "Caudal de salida"),
    ("Spread", "Dispersión"),
    (
        "What comes in less what goes out: {} % of the flow.",
        "Lo que entra menos lo que sale: {} % del caudal.",
    ),
    (
        "What comes in would be at {} K once mixed, and what goes out is at {} K.",
        "Lo que entra quedaría a {} K una vez mezclado, y lo que sale está a {} K.",
    ),
    ("Inlets and outlets", "Entradas y salidas"),
    (
        "A pipe that turns a right angle, with a thinner one that joins it in the bend and brings a warmer stream: the first tutorial of Ansys Fluent. Half of it is meshed in 3D, with layers on the walls. Incompressible and steady (simpleFoam): laminar below a Reynolds number of 2300, k-ω SST above it. The heat does not change the flow. The results give the flow, the pressure and the temperature at each inlet and outlet.",
        "Un tubo que gira en ángulo recto, con otro más fino que se une a él en la curva y trae una corriente más caliente: el primer tutorial de Ansys Fluent. Se malla la mitad en 3D, con capas en las paredes. Incompresible y estacionario (simpleFoam): laminar por debajo de un número de Reynolds de 2300 y k-ω SST por encima. El calor no cambia el flujo. Los resultados dan el caudal, la presión y la temperatura en cada entrada y salida.",
    ),
    (
        "What flows inside a part read from a file: the closed surface of the space the fluid fills, or the solid part around it, as an STL, OBJ, PLY, glTF or STEP. Say which of its pieces are inlets and outlets; a file in one piece is cut into its faces. Meshed in 3D by octree refinement with layers on the walls. Incompressible and steady (simpleFoam): laminar below a Reynolds number of 2300, k-ω SST above it. The heat does not change the flow.",
        "Lo que circula por dentro de una pieza leída de un archivo: la superficie cerrada del espacio que llena el fluido, o la pieza maciza que lo rodea, en STL, OBJ, PLY, glTF o STEP. Di cuáles de sus partes son entradas y salidas; un archivo de una sola parte se divide en sus caras. Se malla en 3D por refinamiento de octree, con capas en las paredes. Incompresible y estacionario (simpleFoam): laminar por debajo de un número de Reynolds de 2300 y k-ω SST por encima. El calor no cambia el flujo.",
    ),
    (
        "A .stl, .obj, .ply, .gltf, .glb or .step file",
        "Un archivo .stl, .obj, .ply, .gltf, .glb o .step",
    ),
    ("Arrangement", "Disposición"),
    ("constant", "constante"),
    ("The pressure is p/ρ", "La presión es p/ρ"),
    ("Tube bank", "Banco de tubos"),
    (
        "Flow across heated tubes",
        "Flujo a través de tubos calientes",
    ),
    (
        "One period of the tubes of a heat exchanger, deep in the bank, where every row sees the same flow. Incompressible and steady (simpleFoam), or followed in time (pimpleFoam): laminar below a Reynolds number of 300, k-ω SST above it. The heat does not change the flow. The results give the Nusselt number and the pressure drop of a row beside the correlations.",
        "Un periodo de los tubos de un intercambiador de calor, en el interior del banco, donde todas las filas ven el mismo flujo. Incompresible y estacionario (simpleFoam), o seguido en el tiempo (pimpleFoam): laminar por debajo de un número de Reynolds de 300 y k-ω SST por encima. El calor no cambia el flujo. Los resultados dan el número de Nusselt y la caída de presión de una fila junto a las correlaciones.",
    ),
    ("Staggered", "Al tresbolillo"),
    ("In line", "En línea"),
    ("Tube diameter", "Diámetro de los tubos"),
    ("Between tubes of a row", "Entre tubos de una fila"),
    ("Between rows", "Entre filas"),
    ("Speed ahead of the tubes", "Velocidad delante de los tubos"),
    ("Fluid temperature", "Temperatura del fluido"),
    ("Tubes", "Tubos"),
    ("Cells around half a tube", "Celdas alrededor de medio tubo"),
    (
        "Pressure drop of a row, over ρU²/2",
        "Caída de presión de una fila, sobre ρU²/2",
    ),
    (
        "The speed is the mean one where the tubes leave the least room. The references are fits to measurements, which scatter by 15 to 25 %.",
        "La velocidad es la media donde los tubos dejan menos sitio. Las referencias son ajustes a medidas, que se dispersan entre un 15 y un 25 %.",
    ),
    (
        "Tubes in line above a Reynolds number of about 50 000: even followed in time, the heat can read a third low and the pressure drop half of what is measured.",
        "Tubos en línea por encima de un número de Reynolds de unos 50 000: incluso siguiendo el flujo en el tiempo, el calor puede salir un tercio bajo y la caída de presión, la mitad de lo medido.",
    ),
    ("From a file", "Desde un archivo"),
    (
        "A .dat file with the coordinates of the profile",
        "Un archivo .dat con las coordenadas del perfil",
    ),
    (
        "Read the file of the profile first",
        "Lee antes el archivo del perfil",
    ),
    ("No viscosity", "Sin viscosidad"),
    (
        "Set the pressure from the Reynolds number",
        "Sacar la presión del número de Reynolds",
    ),
    (
        "Turbulent viscosity over the air's",
        "Viscosidad turbulenta sobre la del aire",
    ),
    ("Lift coefficient", "Coeficiente de sustentación"),
    ("Mach number", "Número de Mach"),
    ("Drag coefficient", "Coeficiente de resistencia"),
    ("Of which friction", "De ella, por fricción"),
    (
        "Moment coefficient about the quarter chord",
        "Coeficiente de momento respecto al cuarto de cuerda",
    ),
    ("Lift over drag", "Sustentación entre resistencia"),
    (
        "Where the pressure coefficient is below {} the air goes faster than sound.",
        "Donde el coeficiente de presión baja de {} el aire va más rápido que el sonido.",
    ),
    (
        "The air stays slower than sound all along the profile.",
        "El aire va más lento que el sonido en todo el perfil.",
    ),
    ("Along the chord", "A lo largo de la cuerda"),
    (
        "Drawn upside down, as is usual: the suction that lifts is up.",
        "Dibujado del revés, como es costumbre: la succión que sustenta va arriba.",
    ),
    ("{} % of the chord", "{} % de la cuerda"),
    ("Compressible airfoil", "Perfil compresible"),
    (
        "Near the speed of sound, with shocks",
        "Cerca de la velocidad del sonido, con choques",
    ),
    (
        "An airfoil in air near the speed of sound, where shocks stand on it: compressible, steady (vortiaCentralFoam), without viscosity or turbulent with k-ω SST or Spalart–Allmaras, on a C-grid Vortia meshes itself. Its lift, drag and pressure along the chord are in the results. The RAE 2822 at Mach 0.73 by default, a wind-tunnel test Fluent is also checked against.",
        "Un perfil en aire cerca de la velocidad del sonido, donde aparecen ondas de choque: compresible, estacionario (vortiaCentralFoam), sin viscosidad o turbulento con k-ω SST o Spalart–Allmaras, en una malla en C que Vortia genera por sí mismo. Su sustentación, su resistencia y la presión a lo largo de la cuerda salen en los resultados. Por defecto, el RAE 2822 a Mach 0,73, un ensayo en túnel con el que también se comprueba Fluent.",
    ),
    (
        "Tubes in line: a steady flow runs straight between them and leaves still fluid behind each. In a real bank it swings and mixes, so the heat and the pressure drop can read half of what is measured.",
        "Tubos en línea: un flujo estacionario pasa recto entre ellos y deja fluido quieto detrás de cada uno. En un banco real oscila y se mezcla, así que el calor y la caída de presión pueden salir la mitad de lo que se mide.",
    ),
    (
        "These are means over {} s of a flow followed in time.",
        "Son medias sobre {} s de un flujo seguido en el tiempo.",
    ),
    (
        "This is one moment of a flow that changes with time, not its mean. Solve it for longer, until it averages.",
        "Es un instante de un flujo que cambia con el tiempo, no su media. Resuélvelo durante más tiempo, hasta que promedie.",
    ),
    (
        "Create the case in time instead of steady to follow how it swings.",
        "Crea el caso en el tiempo en vez de estacionario para seguir cómo oscila.",
    ),
    ("Fan or pump", "Ventilador o bomba"),
    (
        "A centrifugal wheel, with or without casing",
        "Un rodete centrífugo, con carcasa o sin ella",
    ),
    (
        "The wheel of a centrifugal fan or pump: curved blades between two discs, alone or in a spiral casing. Incompressible, turbulent and steady (simpleFoam), with the fluid around the blades solved in a frame that turns with them, in a section of one cell between the discs or in 3D. The results give the torque, the power, the head and the efficiency. By default, the pump wheel Pedersen, Larsen and Jacobsen measured in 2003.",
        "El rodete de un ventilador o una bomba centrífugos: palas curvas entre dos discos, solo o dentro de una carcasa en espiral. Incompresible, turbulento y estacionario (simpleFoam), con el fluido que rodea las palas resuelto en un sistema que gira con ellas, en una sección de una celda entre los discos o en 3D. Los resultados dan el par, la potencia, la altura y el rendimiento. De entrada, el rodete de bomba que midieron Pedersen, Larsen y Jacobsen en 2003.",
    ),
    (
        "A section, one cell high",
        "Una sección, de una celda de alto",
    ),
    ("The whole wheel, in 3D", "El rodete entero, en 3D"),
    ("Wheel diameter", "Diámetro del rodete"),
    ("Height at the inlet", "Altura en la entrada"),
    ("Height at the outlet", "Altura en la salida"),
    (
        "Blade angle at the inlet",
        "Ángulo de la pala en la entrada",
    ),
    (
        "Blade angle at the outlet",
        "Ángulo de la pala en la salida",
    ),
    ("Given at the inlet", "Dato en la entrada"),
    ("Expected flow", "Caudal previsto"),
    ("Spiral casing", "Carcasa en espiral"),
    (
        "Casing radius at the tongue",
        "Radio de la carcasa en la lengüeta",
    ),
    ("Casing radius at its end", "Radio de la carcasa al final"),
    ("Casing height at its end", "Altura de la carcasa al final"),
    ("Duct length", "Longitud del conducto"),
    (
        "A blade's angle is the one it makes with the circle it crosses: under 90° it leans back, over 90° forward. A casing fits the flow until you change its numbers.",
        "El ángulo de una pala es el que forma con la circunferencia que cruza: por debajo de 90° se inclina hacia atrás y por encima, hacia delante. La carcasa se ajusta al caudal mientras no cambies sus medidas.",
    ),
    (
        "Solving the whole wheel takes some minutes.",
        "Resolver el rodete entero lleva unos minutos.",
    ),
    ("Rise of the total pressure", "Aumento de la presión total"),
    ("Head", "Altura manométrica"),
    ("Hydraulic efficiency", "Rendimiento hidráulico"),
    (
        "The efficiency leaves out what leaks back past the wheel and what rubs on the outside of its discs: a real machine has less.",
        "El rendimiento no cuenta lo que se fuga de vuelta junto al rodete ni lo que roza por fuera de sus discos: el de una máquina real es menor.",
    ),
    (
        "This is a section: its flow, torque and power are those of each metre along the axis.",
        "Esto es una sección: su caudal, su par y su potencia son los de cada metro a lo largo del eje.",
    ),
    ("Only the part that repeats", "Solo la parte que se repite"),
    (
        "One part of {} is solved, and what leaves through one of its sides comes in through the other: the figures are those of all of them.",
        "Se resuelve una parte de {}, y lo que sale por uno de sus lados entra por el otro: las cifras son las de todas juntas.",
    ),
    ("The blades", "Las palas"),
    ("Still, in one position", "Quietas, en una posición"),
    ("Turning in time", "Girando en el tiempo"),
    ("Revolutions", "Vueltas"),
    (
        "The blades go past the baffles step by step. It takes some minutes in a section, and a few for each turn in 3D.",
        "Las palas pasan ante los deflectores paso a paso. Tarda unos minutos en una sección, y unos pocos por cada vuelta en 3D.",
    ),
    (
        "The torque is the mean of the last turn, in which it went from {} to {}. The table is of its last moment.",
        "El par es la media de la última vuelta, en la que fue de {} a {}. La tabla es de su último momento.",
    ),
    ("Turbine", "Turbina"),
    ("With a disc", "Con disco"),
    ("Pitched blades", "Palas inclinadas"),
    ("Blade pitch", "Inclinación de las palas"),
    ("outwards", "hacia fuera"),
    ("downwards", "hacia abajo"),
    ("upwards", "hacia arriba"),
    ("along the axis", "a lo largo del eje"),
    ("Mean around the axis", "Media alrededor del eje"),
    (
        "What a probe that stands still reads on average as the blades go by.",
        "Lo que lee de media una sonda quieta mientras pasan las palas.",
    ),
    ("with the turn", "en el sentido del giro"),
    ("magnitude", "módulo"),
    ("Flow over {}", "Caudal entre {}"),
    ("What the blades push", "Lo que mueven las palas"),
    (
        "Blades on a shaft that comes in from above. Pitched above 0 degrees they push the liquid down, and below 0 up, whichever way they turn. Solving it takes some minutes.",
        "Palas sobre un eje que entra por arriba. Inclinadas más de 0 grados empujan el líquido hacia abajo, y menos de 0 hacia arriba, giren hacia donde giren. Resolverlo tarda unos minutos.",
    ),
    ("Stirred tank", "Depósito agitado"),
    (
        "Blades that turn in a tank",
        "Palas que giran en un depósito",
    ),
    (
        "A tank with a rotor in the middle, seen from above, with or without baffles on its wall. Incompressible and steady (simpleFoam), with the fluid around the blades solved in a frame that turns with them: laminar below a Reynolds number of 300, turbulent above it. The results give the torque and the power for each metre of blade. Without blades or baffles it is the flow between two cylinders, whose laminar torque is known exactly. The whole tank can also be solved in 3D, with a Rushton turbine or with pitched blades.",
        "Un depósito con un rotor en el centro, visto desde arriba, con o sin deflectores en la pared. Incompresible y estacionario (simpleFoam), con el fluido que rodea las palas resuelto en un sistema que gira con ellas: laminar por debajo de un número de Reynolds de 300, turbulento por encima. Los resultados dan el par y la potencia por cada metro de pala. Sin palas ni deflectores es el flujo entre dos cilindros, cuyo par laminar se conoce de forma exacta. También se puede resolver el depósito entero en 3D, con una turbina Rushton o con palas inclinadas.",
    ),
    ("Tank diameter", "Diámetro del depósito"),
    ("Rotor diameter", "Diámetro del rotor"),
    ("Shaft diameter", "Diámetro del eje"),
    ("What is solved", "Qué se resuelve"),
    ("A section, in 2D", "Una sección, en 2D"),
    ("The whole tank, in 3D", "El depósito entero, en 3D"),
    ("Liquid depth", "Profundidad del líquido"),
    ("Turbine above the bottom", "Turbina sobre el fondo"),
    (
        "A disc turbine under a shaft that comes in from above, with the usual proportions. Solving it takes some minutes.",
        "Una turbina de disco bajo un eje que entra por arriba, con las proporciones habituales. Resolverla lleva unos minutos.",
    ),
    ("Disc diameter", "Diámetro del disco"),
    ("Disc thickness", "Grosor del disco"),
    ("Blade height", "Altura de las palas"),
    ("Blade width", "Ancho de las palas"),
    ("Blade length", "Largo de las palas"),
    ("Blades", "Palas"),
    ("Blade thickness", "Grosor de las palas"),
    ("Baffles", "Deflectores"),
    ("Baffle width", "Ancho de los deflectores"),
    ("Baffle thickness", "Grosor de los deflectores"),
    ("Rotor", "Rotor"),
    ("Power", "Potencia"),
    ("Torque to turn it", "Par para hacerlo girar"),
    ("Power over {}", "Potencia entre {}"),
    (
        "Exact torque between two cylinders",
        "Par exacto entre dos cilindros",
    ),
    ("Torque on each wall", "Par en cada pared"),
    ("Friction", "Fricción"),
    (
        "{} rpm, {} m across, Reynolds number {}",
        "{} rpm, {} m de diámetro, número de Reynolds {}",
    ),
    (
        "The flow behind the blades swings: the torque is the mean of the last {} iterations, in which it went from {} to {}. The table is of the last one.",
        "El flujo detrás de las palas oscila: el par es la media de las últimas {} iteraciones, en las que fue de {} a {}. La tabla es de la última.",
    ),
    (
        "In a closed tank the walls that stand still take the torque the rotor gives. Here they differ by {} %.",
        "En un depósito cerrado las paredes quietas reciben el par que da el rotor. Aquí difieren un {} %.",
    ),
    (
        "The case does not say the density of its fluid: torque and power are divided by it.",
        "El caso no dice la densidad de su fluido: el par y la potencia están divididos por ella.",
    ),
    (
        "This is a section, for each metre of blade: nothing comes in from above or below, as in a real tank, so its power is not that of a whole impeller.",
        "Es una sección, por cada metro de pala: no entra nada por encima ni por debajo, como sí ocurre en un depósito real, así que su potencia no es la de un rodete completo.",
    ),
    (
        "The blades stay where they are drawn while the fluid turns around them. If something fixed is near, another position gives a somewhat different torque.",
        "Las palas se quedan donde están dibujadas mientras el fluido gira a su alrededor. Si hay algo fijo cerca, otra posición da un par algo distinto.",
    ),
    (
        "Wall functions do not find well where the flow leaves a round tube: the heat can read 40 % low and the pressure drop 40 % high. Use a first cell at y+ = 1.",
        "Las funciones de pared no aciertan bien dónde se separa el flujo de un tubo redondo: el calor puede salir un 40 % bajo y la caída de presión un 40 % alta. Usa una primera celda con y+ = 1.",
    ),
    (
        "Staggered tubes, {} × {} diameters apart, Reynolds number {}",
        "Tubos al tresbolillo, separados {} × {} diámetros, número de Reynolds {}",
    ),
    (
        "Tubes in line, {} × {} diameters apart, Reynolds number {}",
        "Tubos en línea, separados {} × {} diámetros, número de Reynolds {}",
    ),
    ("Friction coefficient", "Coeficiente de fricción"),
    ("Pressure coefficient", "Coeficiente de presión"),
    ("Around a tube", "Alrededor de un tubo"),
    (
        "{}° from where the flow meets it",
        "{}° desde donde llega el flujo",
    ),
    ("distance {}", "distancia {}"),
    ("Nusselt number", "Número de Nusselt"),
    ("Friction factor f", "Factor de fricción f"),
    (
        "Heat transfer in a pipe",
        "Transferencia de calor en un tubo",
    ),
    (
        "A round pipe, or the space between two wide plates, whose wall heats or cools what flows through it. Incompressible and steady (simpleFoam): laminar below a Reynolds number of 2300, k-ω SST above it. The heat does not change the flow. The results give the Nusselt number and the friction beside those of a smooth pipe.",
        "Un tubo redondo, o el espacio entre dos placas anchas, cuya pared calienta o enfría lo que circula por dentro. Incompresible y estacionario (simpleFoam): laminar por debajo de un número de Reynolds de 2300 y k-ω SST por encima. El calor no cambia el flujo. Los resultados dan el número de Nusselt y la fricción junto a los de un tubo liso.",
    ),
    ("Round pipe", "Tubo redondo"),
    ("Between plates", "Entre placas"),
    ("Distance between the plates", "Distancia entre las placas"),
    (
        "Heat capacity per volume",
        "Capacidad calorífica por volumen",
    ),
    ("Duct", "Conducto"),
    ("This case", "Este caso"),
    ("Reference", "Referencia"),
    ("Difference", "Diferencia"),
    (
        "Reynolds number {}, {} diameters from the inlet",
        "Número de Reynolds {}, a {} diámetros de la entrada",
    ),
    (
        "The reference is the exact laminar solution.",
        "La referencia es la solución laminar exacta.",
    ),
    (
        "The reference is a smooth pipe: Gnielinski's correlation for the heat, within about 10 %, and Petukhov's for the friction.",
        "La referencia es un tubo liso: la correlación de Gnielinski para el calor, con un margen de un 10 %, y la de Petukhov para la fricción.",
    ),
    (
        "Between Reynolds numbers of 2300 and 3000 a duct is neither laminar nor turbulent: no correlation holds there.",
        "Entre números de Reynolds de 2300 y 3000 un conducto no es ni laminar ni turbulento: ahí no vale ninguna correlación.",
    ),
    (
        "The first cells are neither inside the layer at the wall (y+ up to 5) nor beyond it (30 or more): the heat and the friction can read 20 % low.",
        "Las primeras celdas no están ni dentro de la capa de la pared (y+ hasta 5) ni más allá de ella (30 o más): el calor y la fricción pueden salir un 20 % bajos.",
    ),
    (
        "The flow has not settled along the duct: make it longer to compare.",
        "El flujo no se ha asentado a lo largo del conducto: hazlo más largo para comparar.",
    ),
    (
        "Air moved by a hot wall",
        "Aire movido por una pared caliente",
    ),
    (
        "A closed box of air with a hot wall and a cold one: the fluid moves because the warm side weighs less. Laminar and steady (buoyantBoussinesqSimpleFoam), for temperature differences of up to about 30 K in air and Rayleigh numbers of up to about 10⁸. The case of de Vahl Davis (1983).",
        "Una caja cerrada de aire con una pared caliente y otra fría: el fluido se mueve porque el lado caliente pesa menos. Laminar y estacionario (buoyantBoussinesqSimpleFoam), para diferencias de temperatura de hasta unos 30 K en aire y números de Rayleigh de hasta unos 10⁸. El caso de de Vahl Davis (1983).",
    ),
    ("Hot wall", "Pared caliente"),
    ("Cold wall", "Pared fría"),
    ("Cells up", "Celdas en altura"),
    ("Rayleigh number", "Número de Rayleigh"),
    ("Cell edges", "Aristas de las celdas"),
    ("Cells", "Celdas"),
    ("Cells across", "Celdas a lo ancho"),
    ("Cells ahead", "Celdas por delante"),
    ("Cells along", "Celdas a lo largo"),
    ("Cells along a side", "Celdas por lado"),
    ("Cells along the plate", "Celdas a lo largo de la placa"),
    ("Channel", "Canal"),
    ("Checking", "Comprobando"),
    ("Choose at least one wall.", "Elige al menos una pared."),
    ("Close", "Cerrar"),
    ("Close a dialog", "Cerrar un diálogo"),
    ("Close case", "Cerrar el caso"),
    ("Close the case", "Cerrar el caso"),
    ("Colour by", "Colorear por"),
    ("Conditions", "Condiciones"),
    ("Conical nozzle", "Tobera cónica"),
    ("Converged", "Convergido"),
    ("chords", "cuerdas"),
    ("Forces steady", "Fuerzas estables"),
    (
        "Convergence appears once the solver has checked the run.",
        "La convergencia aparece cuando el solver ha comprobado la ejecución.",
    ),
    ("Converging length", "Longitud convergente"),
    (
        "Enter a turbulence intensity above 0 and below 100 %.",
        "La intensidad de turbulencia debe ser mayor que 0 y menor que 100 %.",
    ),
    (
        "SST requires nonzero inlet velocity.",
        "SST requiere una velocidad de entrada distinta de cero.",
    ),
    (
        "Wall functions · Inlet eddy viscosity ratio 10",
        "Funciones de pared · Relación de viscosidad turbulenta a molecular de 10 en la entrada",
    ),
    (
        "Inviscid model for comparing velocities. No boundary layer or drag prediction.",
        "Modelo sin viscosidad para comparar velocidades. No predice la capa límite ni la resistencia.",
    ),
    ("2D depth (m)", "Espesor 2D (m)"),
    (
        "Enter a positive 2D depth in metres.",
        "Introduce un espesor 2D positivo en metros.",
    ),
    (
        "Required for volumes and flow rates. Use 1 for unit depth.",
        "Necesario para volúmenes y caudales. Usa 1 para espesor unitario.",
    ),
    (
        "Set unassigned flow boundaries to walls",
        "Asignar como paredes los contornos de flujo pendientes",
    ),
    (
        "This is an archived project. Reopen the enclosing native case to keep its saved settings and results.",
        "Este proyecto está archivado. Vuelve a abrir el caso nativo que lo contiene para conservar sus ajustes y resultados guardados.",
    ),
    (
        "Reopen saved native case",
        "Volver a abrir el caso nativo guardado",
    ),
    ("Create editable case", "Crear caso editable"),
    (
        "Steady incompressible flow",
        "Flujo incompresible estacionario",
    ),
    (
        "New case from mesh only. Fluent materials, settings and results are not applied.",
        "Caso nuevo a partir de la malla. No se aplican los materiales, los ajustes ni los resultados de Fluent.",
    ),
    (
        "Include a verified copy of the Workbench project and its entire _files folder",
        "Incluir una copia verificada del proyecto Workbench y de toda su carpeta _files",
    ),
    (
        "Boundary review · imported type → native role",
        "Revisar contornos · tipo importado → función en Vortia",
    ),
    (
        "Assign a boundary type before creating the case.",
        "Asigna un tipo a cada contorno antes de crear el caso.",
    ),
    ("Invalid source path.", "Ruta de origen no válida."),
    ("Plane of symmetry", "Plano de simetría"),
    ("Unsupported boundary", "Contorno incompatible"),
    (
        "Choose a new folder for the case.",
        "Elige una carpeta nueva para el caso.",
    ),
    ("Velocity inlet", "Entrada de velocidad"),
    ("Pressure outlet", "Salida de presión"),
    ("Inlet velocity (m/s)", "Velocidad de entrada (m/s)"),
    ("Metres per mesh unit", "Metros por unidad de malla"),
    (
        "Enter positive viscosity and scale.",
        "Introduce una viscosidad y una escala positivas.",
    ),
    ("Create case", "Crear el caso"),
    ("Cutting the cells…", "Cortando las celdas…"),
    ("Cutting…", "Cortando…"),
    ("Dark", "Oscuro"),
    ("Density", "Densidad"),
    ("Diverging length", "Longitud divergente"),
    ("End", "Fin"),
    ("End time", "Tiempo final"),
    ("Equations", "Ecuaciones"),
    ("Event", "Evento"),
    (
        "Every setting has to be a number.",
        "Todos los ajustes tienen que ser números.",
    ),
    ("Faces", "Caras"),
    ("Failed", "Fallido"),
    ("Field", "Campo"),
    ("Field change", "Cambio del campo"),
    ("Fields", "Campos"),
    ("File", "Archivo"),
    ("Finished", "Terminado"),
    ("Flat plate", "Placa plana"),
    ("Fluid", "Fluido"),
    ("Flux out", "Flujo de salida"),
    ("Folder for the new case", "Carpeta del caso nuevo"),
    ("File or case folder", "Archivo o carpeta de caso"),
    ("Open a file…", "Abrir un archivo…"),
    ("Open a case folder…", "Abrir carpeta de caso…"),
    ("Open…", "Abrir…"),
    (
        "File picker unavailable. Paste a path or drop a file or case folder here.",
        "No se pudo abrir el selector. Pega una ruta o arrastra aquí un archivo o una carpeta de caso.",
    ),
    ("Follow the system", "Seguir el sistema"),
    ("Following…", "Siguiendo…"),
    (
        "Force and moment on the walls, with their coefficients.",
        "Fuerza y momento sobre las paredes, con sus coeficientes.",
    ),
    ("Forces", "Fuerzas"),
    ("Forces on plate", "Fuerzas sobre la placa"),
    ("From", "Desde"),
    ("From sketch", "Desde un croquis"),
    (
        "One number of saved reports side by side, against the baseline.",
        "Un número de los informes guardados, uno junto a otro, frente al de referencia.",
    ),
    (
        "Save a Section or Forces report, or add a report file, to compare runs.",
        "Guarda un informe de Sección o de Fuerzas, o añade un archivo de informe, para comparar ejecuciones.",
    ),
    ("Baseline", "Referencia"),
    ("{} at {}", "{} en {}"),
    ("Number", "Número"),
    (
        "{} files were not reports.",
        "{} archivos no eran informes.",
    ),
    (
        "A report file from another run",
        "Un archivo de informe de otra ejecución",
    ),
    ("Add", "Añadir"),
    (
        "That report is already in the list.",
        "Ese informe ya está en la lista.",
    ),
    (
        "There are too many reports in the list.",
        "Hay demasiados informes en la lista.",
    ),
    (
        "There are no reports to compare.",
        "No hay informes que comparar.",
    ),
    (
        "Tick at least one more report of the same kind.",
        "Marca al menos un informe más del mismo tipo.",
    ),
    (
        "Different section or reference definitions: compare the assumptions before interpreting a change.",
        "Secciones o referencias distintas: compara las hipótesis antes de interpretar un cambio.",
    ),
    ("Channel with a block", "Canal con un bloque"),
    ("Drawn region", "Región dibujada"),
    ("Around a CAD file", "Alrededor de un archivo CAD"),
    (
        "A part file (.vortia-part)",
        "Un archivo de pieza (.vortia-part)",
    ),
    ("Open part", "Abrir pieza"),
    ("Round edges", "Redondear aristas"),
    ("Chamfer edges", "Achaflanar aristas"),
    ("Row of copies", "Fila de copias"),
    ("Copies round an axis", "Copias alrededor de un eje"),
    ("Copies in all", "Copias en total"),
    ("Step between copies", "Paso entre copias"),
    ("Angle between copies", "Ángulo entre copias"),
    ("A point on each edge", "Un punto de cada arista"),
    ("Add an edge", "Añadir una arista"),
    (
        "The edge nearest each point, within a millimetre, is rounded: type a point on it, such as the middle of the edge.",
        "Se redondea la arista más cercana a cada punto, a menos de un milímetro: escribe un punto de ella, como el medio de la arista.",
    ),
    ("Save part", "Guardar pieza"),
    ("Opened {}", "Abierto {}"),
    (
        "The kernel stopped on this part: change the last feature.",
        "El núcleo se detuvo con esta pieza: cambia la última operación.",
    ),
    ("Remove corner", "Quitar vértice"),
    ("Add a corner", "Añadir un vértice"),
    ("NACA", "NACA"),
    ("Use this wing section", "Usar este perfil alar"),
    ("A .dxf drawing", "Un dibujo .dxf"),
    ("Use its largest outline", "Usar su contorno mayor"),
    ("Draw the outline", "Dibujar el contorno"),
    ("Use the drawn outline", "Usar el contorno dibujado"),
    ("Box", "Caja"),
    ("Cylinder", "Cilindro"),
    ("Cone", "Cono"),
    ("Sphere", "Esfera"),
    ("Torus", "Toro"),
    ("Extruded outline", "Contorno extruido"),
    ("Turned outline", "Contorno girado"),
    ("Cut away", "Restar"),
    ("Keep what both share", "Quedarse con lo común"),
    ("Lower corner", "Esquina inferior"),
    ("Centre of the base", "Centro de la base"),
    ("Radius at the base", "Radio en la base"),
    ("Radius at the top", "Radio en la punta"),
    ("Centre", "Centro"),
    ("Radius of the ring", "Radio del anillo"),
    ("Radius of the tube", "Radio del tubo"),
    ("Plane of the outline (z)", "Plano del contorno (z)"),
    (
        "Length it is pushed along z",
        "Longitud que se extruye en z",
    ),
    ("Outline", "Contorno"),
    (
        "The corners in order, in the plane of the outline.",
        "Los vértices en orden, en el plano del contorno.",
    ),
    (
        "A point of the axis (along z)",
        "Un punto del eje (paralelo a z)",
    ),
    ("Turned through", "Giro de"),
    ("Profile", "Perfil"),
    (
        "The corners in order: the distance from the axis, then the height.",
        "Los vértices en orden: la distancia al eje y después la altura.",
    ),
    ("Part", "Pieza"),
    (
        "The part could not be built.",
        "No se pudo construir la pieza.",
    ),
    ("{} corners", "{} vértices"),
    ("Model a part", "Modelar una pieza"),
    ("A wing", "Un ala"),
    (
        "A wing of constant NACA 2412 section: a metre of chord, two of span.",
        "Un ala de perfil NACA 2412 constante: un metro de cuerda y dos de envergadura.",
    ),
    ("Move up", "Subir"),
    ("Move down", "Bajar"),
    ("Remove", "Quitar"),
    ("Building the part…", "Construyendo la pieza…"),
    (
        "Volume {} m³, surface {} m²",
        "Volumen {} m³, superficie {} m²",
    ),
    ("File to export to", "Archivo de destino"),
    ("Save as STL", "Guardar como STL"),
    ("Save as STEP", "Guardar como STEP"),
    ("Pick in the viewer", "Elegir en el visor"),
    (
        "Click the edges to round or bevel; click a chosen edge again to let it go. The picture shows the part as it is before this step.",
        "Pulsa las aristas que redondear o achaflanar; vuelve a pulsar una elegida para soltarla. La imagen muestra la pieza tal como está antes de este paso.",
    ),
    ("Finish picking", "Terminar de elegir"),
    ("Saved {}", "Guardado {}"),
    (
        "Model a part first: add a feature.",
        "Modela primero una pieza: añade una operación.",
    ),
    (
        "The part is still being built.",
        "La pieza todavía se está construyendo.",
    ),
    (
        "The flow comes along x.",
        "La corriente viene a lo largo de x.",
    ),
    (
        "Nothing yet. Add a shape, or a wing to start from; each next shape can be added to the part, cut out of it or intersected with it.",
        "Todavía nada. Añade una forma, o un ala para empezar; cada forma siguiente se puede sumar a la pieza, restarle o intersecarse con ella.",
    ),
    (
        "A part you model here with Nodalia's own kernel, like the ones of Torno and Forja: boxes, cylinders, cones, spheres, tori, a wing section or a DXF outline pushed along an axis, an outline turned about it, each added to the part, cut out of it or intersected with it. The flow around it is meshed in 3D by octree refinement (Spalart–Allmaras or k-ω SST); the part can also be saved as an STL. The drag is the force on the patch `body`.",
        "Una pieza que modelas aquí con el núcleo propio de Nodalia, como el de Torno y Forja: cajas, cilindros, conos, esferas, toros, un perfil alar o un contorno DXF extruido a lo largo de un eje, un contorno girado alrededor de él, cada uno sumado a la pieza, restado de ella o intersecado con ella. El flujo alrededor se malla en 3D por refinamiento de octree (Spalart–Allmaras o k-ω SST); la pieza también se puede guardar como STL. La resistencia es la fuerza sobre el parche `body`.",
    ),
    (
        "A body read from a file in a wind tunnel built around it: an STL, OBJ, PLY, glTF or STEP surface is meshed in 3D by octree refinement (Spalart–Allmaras or k-ω SST), a DXF drawing, say the side of a car or a wing section, in 2D with triangles (laminar, incompressible). The drag is the force on the patch `body`.",
        "Un cuerpo leído de un archivo en un túnel de viento construido a su alrededor: una superficie STL, OBJ, PLY, glTF o STEP se malla en 3D por refinamiento de octree (Spalart–Allmaras o k-ω SST); un dibujo DXF, por ejemplo el perfil de un coche o una sección de ala, se malla en 2D con triángulos (laminar, incompresible). La resistencia es la fuerza sobre el parche `body`.",
    ),
    ("Say which file to read.", "Indica qué archivo leer."),
    (
        "The scale of the file must be a positive number.",
        "La escala del archivo debe ser un número positivo.",
    ),
    ("Read a file first.", "Lee antes un archivo."),
    (
        "A .stl, .obj, .ply, .gltf, .glb, .step or .dxf file",
        "Un archivo .stl, .obj, .ply, .gltf, .glb, .step o .dxf",
    ),
    ("Read file", "Leer archivo"),
    ("Scale of the file", "Escala del archivo"),
    (
        "Multiplies every length of the file: 0.001 turns the millimetres of an STL, OBJ, PLY or glTF into metres. A STEP file carries its own unit.",
        "Multiplica todas las longitudes del archivo: 0,001 convierte en metros los milímetros de un STL, OBJ, PLY o glTF. Un archivo STEP lleva su propia unidad.",
    ),
    ("The body", "El cuerpo"),
    (
        "{} triangles, {} × {} × {} m",
        "{} triángulos, {} × {} × {} m",
    ),
    (
        "The surface is not closed: {} open edges, {} shared by more than two triangles.",
        "La superficie no es cerrada: {} aristas abiertas, {} compartidas por más de dos triángulos.",
    ),
    ("Making the case…", "Creando el caso…"),
    ("Repair the surface", "Reparar la superficie"),
    ("Repairing the surface…", "Reparando la superficie…"),
    (
        "The surface is still being repaired.",
        "La superficie todavía se está reparando.",
    ),
    (
        "Welds the corners written twice, takes out triangles with no area and repeated ones, turns triangles to agree, and fills small holes. What it cannot decide is left and counted.",
        "Une las esquinas escritas dos veces, quita los triángulos sin área y los repetidos, gira los triángulos para que concuerden y rellena los agujeros pequeños. Lo que no puede decidir se deja y se cuenta.",
    ),
    (
        "{} corners welded into their neighbours",
        "{} esquinas unidas a las vecinas",
    ),
    (
        "{} triangles with no area removed",
        "{} triángulos sin área quitados",
    ),
    (
        "{} repeated triangles removed",
        "{} triángulos repetidos quitados",
    ),
    (
        "{} triangles turned to agree with their neighbours",
        "{} triángulos girados para concordar con sus vecinos",
    ),
    (
        "{} closed pieces turned right way out",
        "{} piezas cerradas puestas del derecho",
    ),
    (
        "{} holes filled with {} triangles",
        "{} agujeros rellenados con {} triángulos",
    ),
    ("Nothing needed repairing.", "No hacía falta reparar nada."),
    (
        "The surface is now closed and consistently wound: {} triangles.",
        "La superficie ya es cerrada y coherente: {} triángulos.",
    ),
    (
        "Still not closed: {} open edges, {} shared by more than two triangles, {} edges wound against their neighbour.",
        "Sigue sin cerrarse: {} aristas abiertas, {} compartidas por más de dos triángulos, {} aristas orientadas al revés que su vecina.",
    ),
    (
        "Reference length (0: along the stream)",
        "Longitud de referencia (0: a lo largo de la corriente)",
    ),
    ("Tunnel ahead of the body", "Túnel delante del cuerpo"),
    ("Tunnel behind the body", "Túnel detrás del cuerpo"),
    ("Tunnel at each side", "Túnel a cada lado"),
    ("Base cells along the length", "Celdas base a lo largo"),
    ("Refinements at the body", "Refinados en el cuerpo"),
    ("Refinements in the wake", "Refinados en la estela"),
    (
        "The free-stream pressure",
        "La presión de la corriente libre",
    ),
    (
        "Cp and Cf on the faces of the walls chosen in Forces.",
        "Cp y Cf en las caras de las paredes elegidas en Fuerzas.",
    ),
    ("Plot along", "Dibujar a lo largo de"),
    ("Free-stream pressure", "Presión de la corriente libre"),
    ("Show the coefficients", "Mostrar los coeficientes"),
    ("Reading the faces…", "Leyendo las caras…"),
    (
        "Pressure coefficient (suction up)",
        "Coeficiente de presión (succión arriba)",
    ),
    (
        "Friction along the stream",
        "Fricción a lo largo de la corriente",
    ),
    ("Dynamic pressure", "Presión dinámica"),
    ("Cp, lowest and highest", "Cp, mínimo y máximo"),
    ("Cf, lowest and highest", "Cf, mínimo y máximo"),
    (
        "Share of the area with reversed flow",
        "Parte del área con flujo invertido",
    ),
    ("There are no faces to plot", "No hay caras que dibujar"),
    ("Paint Cp on the body", "Pintar Cp sobre el cuerpo"),
    ("Paint Cf on the body", "Pintar Cf sobre el cuerpo"),
    ("Back to the field", "Volver al campo"),
    ("Hide", "Ocultar"),
    ("Display", "Mostrar"),
    ("Properties", "Propiedades"),
    ("Wall by part", "Pared por pieza"),
    (
        "A wall for each of the {} parts, to read their forces apart",
        "Una pared para cada una de las {} piezas, para leer sus fuerzas por separado",
    ),
    ("Prism layers on the wall", "Capas prismáticas en la pared"),
    ("Growth of each layer", "Crecimiento de cada capa"),
    (
        "First layer for y+ (0: a tenth of the cell)",
        "Primera capa para y+ (0: una décima de la celda)",
    ),
    ("Laminar", "Laminar"),
    ("The drawing", "El dibujo"),
    ("{} closed outlines", "{} contornos cerrados"),
    ("Size {} × {} mm", "Tamaño {} × {} mm"),
    ("Layers: {}", "Capas: {}"),
    ("Kinematic viscosity", "Viscosidad cinemática"),
    (
        "Cell size at the body (0: automatic)",
        "Tamaño de celda en el cuerpo (0: automático)",
    ),
    ("Depth of the one cell", "Espesor de la única celda"),
    (
        "Name one edge inlet: the fluid comes in there.",
        "Pon el nombre «inlet» a una arista: por ahí entra el fluido.",
    ),
    (
        "Name one edge outlet: the fluid leaves there.",
        "Pon el nombre «outlet» a una arista: por ahí sale el fluido.",
    ),
    ("Name of edge {}", "Nombre de la arista {}"),
    ("Size of the triangles", "Tamaño de los triángulos"),
    ("Show the loading banner", "Mostrar el banner de carga"),
    (
        "The picture that covers the window while Vortia gets ready",
        "La imagen que cubre la ventana mientras Vortia se prepara",
    ),
    ("Starting…", "Iniciando…"),
    ("Check for updates…", "Buscar actualizaciones…"),
    ("A saved sketch", "Un croquis guardado"),
    ("Open sketch", "Abrir croquis"),
    ("Blank", "En blanco"),
    ("Build a structure", "Construir una estructura"),
    (
        "Give its dimensions and loads; the model is written for you to keep editing.",
        "Da sus dimensiones y cargas; el modelo se escribe para que sigas editándolo.",
    ),
    ("Kind", "Tipo de estructura"),
    ("Continuous beam", "Viga continua"),
    ("Plane frame", "Pórtico plano"),
    ("Truss", "Cercha"),
    ("Space frame", "Pórtico espacial"),
    ("Spans", "Vanos"),
    ("Bays", "Crujías"),
    ("Bays along x", "Crujías en x"),
    ("Bays along z", "Crujías en z"),
    ("Storeys", "Plantas"),
    ("Truss span", "Luz de la cercha"),
    ("Panels", "Paneles"),
    ("Load per top node", "Carga por nudo superior"),
    ("Load on beams", "Carga en vigas"),
    ("Lateral force per floor", "Fuerza lateral por planta"),
    ("Fixed bases", "Bases empotradas"),
    ("Member section", "Perfil de las barras"),
    ("Beam section", "Perfil de las vigas"),
    ("Column section", "Perfil de los pilares"),
    (
        "A rolled name (IPE300, HEA200) or Name rect b=200 h=400 (mm).",
        "Un perfil laminado (IPE300, HEA200) o Nombre rect b=200 h=400 (mm).",
    ),
    ("Build", "Construir"),
    ("Plane model", "Modelo plano"),
    ("Space model", "Modelo espacial"),
    ("Shape", "Forma"),
    ("Drawn outline", "Contorno dibujado"),
    ("Rectangle with a hole", "Rectángulo con agujero"),
    ("Draw your own from", "Dibujar el tuyo desde"),
    ("L shape", "Forma en L"),
    ("Done", "Hecho"),
    (
        "Edges that share a name are one line: give it one condition.",
        "Los bordes que comparten nombre son una línea: dale una sola condición.",
    ),
    (
        "Close the outline to give its lines a condition.",
        "Cierra el contorno para dar condiciones a sus líneas.",
    ),
    ("Bottom side", "Lado inferior"),
    ("Right side", "Lado derecho"),
    ("Top side", "Lado superior"),
    ("Left side", "Lado izquierdo"),
    ("Move", "Mover"),
    ("Arc", "Arco"),
    ("Dimension", "Cota"),
    ("Delete", "Borrar"),
    ("Distance", "Distancia"),
    ("Along x", "A lo largo de x"),
    ("Grid", "Rejilla"),
    ("Fit view", "Ajustar la vista"),
    ("Rectangle", "Rectángulo"),
    ("Circle", "Círculo"),
    ("Slot", "Ranura"),
    ("Polygon", "Polígono"),
    ("Fillet", "Empalme"),
    ("Chamfer", "Chaflán"),
    ("Constrain", "Restricción"),
    ("Draw", "Dibujar"),
    ("Modify", "Modificar"),
    ("Hold", "Fijar"),
    ("Horizontal", "Horizontal"),
    ("Vertical", "Vertical"),
    ("Parallel", "Paralela"),
    ("Perpendicular", "Perpendicular"),
    ("Equal", "Igual"),
    ("Tangent", "Tangente"),
    ("Coincident", "Coincidente"),
    ("Fix", "Fijar punto"),
    ("Sides", "Lados"),
    ("Radius", "Radio"),
    (
        "Click a corner of the rectangle.",
        "Pulsa una esquina del rectángulo.",
    ),
    ("Click the opposite corner.", "Pulsa la esquina opuesta."),
    (
        "Click the centre of the circle.",
        "Pulsa el centro del círculo.",
    ),
    (
        "Click a point on the circle.",
        "Pulsa un punto de la circunferencia.",
    ),
    (
        "Click the centre of one round end.",
        "Pulsa el centro de un extremo redondo.",
    ),
    (
        "Click the centre of the other end.",
        "Pulsa el centro del otro extremo.",
    ),
    (
        "Click a point as far from the axis as the slot is wide.",
        "Pulsa un punto tan lejos del eje como ancha sea la ranura.",
    ),
    (
        "Click the centre of the polygon.",
        "Pulsa el centro del polígono.",
    ),
    ("Click a corner.", "Pulsa una esquina."),
    (
        "Click the corner to round.",
        "Pulsa la esquina que quieres redondear.",
    ),
    (
        "Click the corner to cut.",
        "Pulsa la esquina que quieres cortar.",
    ),
    (
        "Click the point to hold in place.",
        "Pulsa el punto que quieres dejar fijo.",
    ),
    ("Click the first edge.", "Pulsa el primer borde."),
    ("Click the second edge.", "Pulsa el segundo borde."),
    ("Click on a corner.", "Pulsa sobre una esquina."),
    ("Pick two different points.", "Elige dos puntos distintos."),
    ("Pick two different edges.", "Elige dos bordes distintos."),
    (
        "Pick a line and an arc or circle.",
        "Elige una línea y un arco o círculo.",
    ),
    (
        "Pick two lines, or two arcs or circles.",
        "Elige dos líneas, o dos arcos o círculos.",
    ),
    ("Pick two lines.", "Elige dos líneas."),
    (
        "Fully defined: nothing can move.",
        "Totalmente definido: nada puede moverse.",
    ),
    (
        "{} degrees of freedom: dimension or constrain more.",
        "{} grados de libertad: añade cotas o restricciones.",
    ),
    ("Click on a point.", "Pulsa sobre un punto."),
    ("Click on an edge.", "Pulsa sobre un borde."),
    (
        "Click where the line starts.",
        "Pulsa donde empieza la línea.",
    ),
    (
        "Click where it ends; Escape stops.",
        "Pulsa donde acaba; Escape la detiene.",
    ),
    ("Click the centre of the arc.", "Pulsa el centro del arco."),
    (
        "Click where the arc starts.",
        "Pulsa donde empieza el arco.",
    ),
    (
        "Click towards where it ends, counter-clockwise.",
        "Pulsa hacia donde acaba, en sentido antihorario.",
    ),
    ("Click the first point.", "Pulsa el primer punto."),
    ("Click the second point.", "Pulsa el segundo punto."),
    (
        "Click an edge to delete it.",
        "Pulsa un borde para borrarlo.",
    ),
    (
        "A closed outline you dimension in a sketch, with a name on every edge: `inlet` is where the fluid comes in, `outlet` where it leaves, `symmetry` a symmetry plane and any other name a wall. Meshed with triangles by Vortia itself and run as laminar, incompressible, steady flow (simpleFoam). The sketch is kept in the case.",
        "Un contorno cerrado que acotas en un croquis, con un nombre en cada arista: `inlet` es por donde entra el fluido, `outlet` por donde sale, `symmetry` un plano de simetría y cualquier otro nombre una pared. Vortia lo malla con triángulos y lo ejecuta como flujo laminar, incompresible y estacionario (simpleFoam). El croquis se guarda en el caso.",
    ),
    (
        "Go to the boundary conditions",
        "Ir a las condiciones de contorno",
    ),
    ("Go to the fluid", "Ir al fluido"),
    ("Go to the mesh", "Ir a la malla"),
    ("Go to the results", "Ir a los resultados"),
    ("Go to the run", "Ir a la ejecución"),
    ("Go to the run settings", "Ir a los ajustes de ejecución"),
    ("Go to the schemes", "Ir a los esquemas"),
    ("Go to the solver numbers", "Ir a los números del solver"),
    ("Go to the turbulence model", "Ir al modelo de turbulencia"),
    ("Go to the viscosity", "Ir a la viscosidad"),
    ("Heat in", "Calor entrante"),
    ("Height", "Altura"),
    ("Home", "Inicio"),
    ("Inlet diameter", "Diámetro de entrada"),
    ("Inlet speed", "Velocidad de entrada"),
    ("Inlet temperature", "Temperatura de entrada"),
    ("Inside", "Interior"),
    ("Integral", "Integral"),
    (
        "It appears once a run has written the flux (phi).",
        "Aparece cuando una ejecución ha escrito el flujo (phi).",
    ),
    ("Keyboard shortcuts", "Atajos de teclado"),
    ("Length", "Longitud"),
    ("Lid speed", "Velocidad de la tapa"),
    ("Light", "Claro"),
    ("Local mass", "Masa local"),
    ("Log", "Registro"),
    ("Look again", "Mirar de nuevo"),
    ("Mass balance", "Balance de masa"),
    ("Maximize", "Maximizar"),
    ("Maximum", "Máximo"),
    ("Mean shear", "Cortante medio"),
    ("Menu", "Menú"),
    ("Mesh", "Malla"),
    ("Minimize", "Minimizar"),
    ("Minimum", "Mínimo"),
    ("Mixing length", "Longitud de mezcla"),
    ("Moments about", "Momentos respecto a"),
    ("Name", "Nombre"),
    ("Net", "Neto"),
    ("New", "Nuevo"),
    ("New case", "Caso nuevo"),
    ("No finite values.", "No hay valores finitos."),
    ("Nothing matches.", "Nada coincide."),
    ("Nothing to save yet.", "Todavía no hay nada que guardar."),
    ("Open", "Abrir"),
    ("Open a case", "Abrir un caso"),
    ("Open recent", "Abrir reciente"),
    ("Save report", "Guardar informe"),
    ("Overview", "Resumen"),
    ("Report", "Informe"),
    ("Line", "Línea"),
    ("Compare", "Comparar"),
    ("Case report", "Informe del caso"),
    (
        "Flux out of all patches",
        "Flujo de salida de todos los patches",
    ),
    ("Total", "Total"),
    (
        "Per unit density: give a density to have them in newtons.",
        "Por unidad de densidad: da una densidad para tenerlas en newtons.",
    ),
    ("Duplicate the case", "Duplicar el caso"),
    ("Outlet diameter", "Diámetro de salida"),
    ("Outlet pressure", "Presión de salida"),
    ("Patch", "Parche"),
    ("Patches", "Parches"),
    ("Pause", "Pausar"),
    ("Pause or resume", "Pausar o reanudar"),
    ("Pause or resume the run", "Pausar o reanudar la ejecución"),
    ("Paused", "En pausa"),
    (
        "Per unit density (m²/s², m³/s²): the solver is incompressible.",
        "Por unidad de densidad (m²/s², m³/s²): el solver es incompresible.",
    ),
    ("Perpendicular to", "Perpendicular a"),
    ("Physics", "Física"),
    ("Planar nozzle", "Tobera plana"),
    ("Planar slot", "Ranura plana"),
    ("Plate length", "Longitud de la placa"),
    ("Points", "Puntos"),
    ("Preferences", "Preferencias"),
    ("Pressure", "Presión"),
    ("Probes", "Sondas"),
    ("Quit", "Salir"),
    ("Read", "Leer"),
    ("Reading the case…", "Leyendo el caso…"),
    ("Reading the field…", "Leyendo el campo…"),
    ("Reading the mesh…", "Leyendo la malla…"),
    ("Reading…", "Leyendo…"),
    ("Ready", "Listo"),
    ("Recent", "Recientes"),
    ("Redo", "Rehacer"),
    ("Reference values", "Valores de referencia"),
    ("Residuals", "Residuos"),
    ("Restore", "Restaurar"),
    ("Results", "Resultados"),
    ("Resume", "Reanudar"),
    ("Revert", "Deshacer los cambios"),
    ("Revolved (5° wedge)", "De revolución (cuña de 5°)"),
    ("Rounded throat", "Garganta redondeada"),
    ("Run", "Ejecutar"),
    ("Run settings", "Ajustes de ejecución"),
    ("Run the case", "Ejecutar el caso"),
    ("Running", "En ejecución"),
    ("Sample", "Muestra"),
    ("Sampling…", "Muestreando…"),
    ("Save", "Guardar"),
    ("Save CSV", "Guardar CSV"),
    (
        "Copying pending edits requires a case starting at zero.",
        "Para copiar cambios pendientes, el caso debe empezar en cero.",
    ),
    (
        "Save or revert your edits before running, or duplicate the case to run a new copy.",
        "Guarda o deshaz los cambios antes de ejecutar, o duplica el caso para calcular una copia.",
    ),
    (
        "Save or revert this field before switching fields.",
        "Guarda o deshaz los cambios antes de cambiar de campo.",
    ),
    (
        "Duplicate the case to save pending edits in a new copy.",
        "Duplica el caso para guardar los cambios pendientes en una copia.",
    ),
    (
        "All archived scalars to CSV",
        "Todos los escalares archivados a CSV",
    ),
    (
        "Say which folder the case goes in.",
        "Indica en qué carpeta va el caso.",
    ),
    ("Schemes", "Esquemas"),
    ("Search commands", "Buscar comandos"),
    ("Section", "Sección"),
    ("Settings", "Ajustes"),
    ("Settling", "Asentándose"),
    ("Setup", "Preparación"),
    (
        "Shear, y+, forces and heat flux of this wall are under Results.",
        "El cortante, y+, las fuerzas y el flujo de calor de esta pared están en Resultados.",
    ),
    ("Side", "Lado"),
    ("Slice", "Corte"),
    ("Slip wall ahead", "Pared deslizante por delante"),
    ("Solver", "Solver"),
    ("Solver numbers", "Números del solver"),
    ("Speed", "Velocidad"),
    ("Start from", "Empezar desde"),
    ("Start time", "Tiempo inicial"),
    ("Stop", "Detener"),
    ("Stop the current run", "Detener la ejecución actual"),
    (
        "Stop the current run and wait for it to finish before opening another case.",
        "Detén la ejecución actual y espera a que termine antes de abrir otro caso.",
    ),
    ("Stop the run", "Detener la ejecución"),
    ("Stopped", "Detenido"),
    ("Stopping", "Deteniendo"),
    ("Straight duct", "Conducto recto"),
    ("Stream along", "Corriente a lo largo de"),
    ("Stream speed", "Velocidad de la corriente"),
    ("Streamlines", "Líneas de corriente"),
    (
        "Stress in Pa, force in N. Shear is the wall's pull on the fluid, so it is negative along the flow.",
        "Tensión en Pa, fuerza en N. El cortante es el tirón de la pared sobre el fluido, así que es negativo a lo largo del flujo.",
    ),
    ("Surface", "Superficie"),
    (
        "That is not a field of the case.",
        "Eso no es un campo del caso.",
    ),
    (
        "The calculation stopped unexpectedly.",
        "El cálculo se detuvo de forma inesperada.",
    ),
    ("The case could not be read.", "No se pudo leer el caso."),
    ("The case has no mesh yet.", "El caso aún no tiene malla."),
    (
        "The case has no results yet. Run it first.",
        "El caso aún no tiene resultados. Ejecútalo primero.",
    ),
    (
        "The case has no wall with results.",
        "El caso no tiene ninguna pared con resultados.",
    ),
    ("The centre of rotation", "El centro de giro"),
    (
        "The conditions cannot change while the case runs.",
        "Las condiciones no pueden cambiar mientras el caso se ejecuta.",
    ),
    ("The density", "La densidad"),
    (
        "The end time has to be after the start time.",
        "El tiempo final tiene que ser posterior al inicial.",
    ),
    (
        "The engine checks these entries when a run starts.",
        "El motor comprueba estas entradas al empezar una ejecución.",
    ),
    ("The field could not be read.", "No se pudo leer el campo."),
    (
        "The flow could not be computed.",
        "No se pudo calcular el flujo.",
    ),
    (
        "The line is outside the mesh",
        "La línea queda fuera de la malla",
    ),
    ("The mesh could not be read.", "No se pudo leer la malla."),
    (
        "The mesh has no boundary patches.",
        "La malla no tiene parches de contorno.",
    ),
    ("The position", "La posición"),
    (
        "The position needs a number.",
        "La posición necesita un número.",
    ),
    ("The reference area", "El área de referencia"),
    ("The reference density", "La densidad de referencia"),
    ("The reference length", "La longitud de referencia"),
    ("The reference pressure", "La presión de referencia"),
    ("The reference speed", "La velocidad de referencia"),
    (
        "The reference speed needs a number.",
        "La velocidad de referencia necesita un número.",
    ),
    ("The run finished.", "La ejecución terminó."),
    (
        "The run was stopped; what was written before stays in the case.",
        "La ejecución se detuvo; lo escrito antes se queda en el caso.",
    ),
    (
        "The section could not be computed.",
        "No se pudo calcular la sección.",
    ),
    (
        "The settings cannot change while the case runs.",
        "Los ajustes no pueden cambiar mientras el caso se ejecuta.",
    ),
    (
        "The solution left its physical range",
        "La solución salió de su rango físico",
    ),
    (
        "The solver's output appears here.",
        "La salida del solver aparece aquí.",
    ),
    (
        "The stream and the lift cannot be along the same axis.",
        "La corriente y la sustentación no pueden ir por el mismo eje.",
    ),
    (
        "The time is not a folder name.",
        "El tiempo no es el nombre de una carpeta.",
    ),
    (
        "The time step has to be greater than zero.",
        "El paso de tiempo tiene que ser mayor que cero.",
    ),
    ("The wedge angle", "El ángulo de la cuña"),
    (
        "The write interval has to be greater than zero.",
        "El intervalo de escritura tiene que ser mayor que cero.",
    ),
    (
        "This patch is not in the mesh.",
        "Este parche no está en la malla.",
    ),
    ("Throat", "Garganta"),
    ("Throat diameter", "Diámetro de la garganta"),
    ("Time", "Tiempo"),
    ("Time limit reached", "Límite de tiempo alcanzado"),
    ("Time step", "Paso de tiempo"),
    ("Turbulence", "Turbulencia"),
    ("Turbulence intensity", "Intensidad de turbulencia"),
    (
        "Turbulent (k-ω SST, wall functions)",
        "Turbulento (k-ω SST, funciones de pared)",
    ),
    ("Type", "Tipo"),
    ("Undo", "Deshacer"),
    ("Value", "Valor"),
    ("Snap to the grid", "Ajustar a la rejilla"),
    ("Node", "Nodo"),
    ("Member", "Barra"),
    (
        "Pick a node or a member with the select tool to see and change it.",
        "Elige un nodo o una barra con la herramienta de selección para verlo y cambiarlo.",
    ),
    ("Support", "Apoyo"),
    ("None", "Ninguno"),
    ("Custom", "A medida"),
    ("Joins", "Une"),
    ("Hinges", "Rótulas"),
    ("Material", "Material"),
    ("Loads on it", "Cargas de la barra"),
    ("{} nodes · {} members", "{} nodos · {} barras"),
    ("Uniform {} kN/m", "Uniforme {} kN/m"),
    (
        "Distributed {} to {} kN/m from {} to {} m",
        "Distribuida de {} a {} kN/m entre {} y {} m",
    ),
    ("Point {} kN at {} m", "Puntual {} kN a {} m"),
    ("Moment {} kN·m at {} m", "Momento {} kN·m a {} m"),
    ("Axial {} kN/m", "Axial {} kN/m"),
    ("Axial {} kN at {} m", "Axial {} kN a {} m"),
    ("Unknown", "Desconocido"),
    ("Viscosity", "Viscosidad"),
    ("Viscous", "Viscoso"),
    ("Volume", "Volumen"),
    ("Walls", "Paredes"),
    (
        "A compressible-flow solver and its desktop app, written in Rust.",
        "Un solver de flujo compresible y su aplicación de escritorio, escritos en Rust.",
    ),
    ("Axisymmetric nozzle", "Tobera axisimétrica"),
    ("Adding up the field…", "Sumando el campo…"),
    ("Adding up the faces…", "Sumando las caras…"),
    ("At", "En"),
    ("To", "Hasta"),
    ("Blocks along the wall", "Bloques a lo largo de la pared"),
    ("Browser", "Explorador"),
    ("line's start", "inicio de la línea"),
    ("line's end", "fin de la línea"),
    ("lift along", "sustentación según"),
    ("positive against the axis", "positivo contra el eje"),
    ("from rho", "de rho"),
    ("y+ (min, mean, max)", "y+ (mín., media, máx.)"),
    (
        "Saved to system/controlDict.",
        "Guardado en system/controlDict.",
    ),
    (
        "steps or s, as the case writes",
        "pasos o s, según escriba el caso",
    ),
    (
        "nonuniform (a value for every cell)",
        "no uniforme (un valor por cada celda)",
    ),
    (
        "Times {} to {} ({} written): mean {} %, worst {} %",
        "Tiempos {} a {} ({} escritos): media {} %, peor {} %",
    ),
    ("{} cells", "{} celdas"),
    ("{} to {} s", "{} a {} s"),
    ("Version {}", "Versión {}"),
    ("Vortia page", "Página de Vortia"),
    ("GitHub", "GitHub"),
    ("Report an issue", "Informar de un fallo"),
    (
        "Part of the Nodalia suite of open engineering tools.",
        "Parte de la suite de herramientas de ingeniería abiertas de Nodalia.",
    ),
    ("Saved to {}.", "Guardado en {}."),
    ("Saved to {}/{}.", "Guardado en {}/{}."),
    ("Running · {}", "En ejecución · {}"),
    ("Forces on {}", "Fuerzas sobre {}"),
    ("Save {}", "Guardar {}"),
    ("Time {}", "Tiempo {}"),
    ("from the {} folder", "de la carpeta {}"),
    ("'{}' is not a folder.", "«{}» no es una carpeta."),
    ("Distance, point {} to {}", "Distancia, punto {} a {}"),
    (
        "Length along, point {} to {}",
        "Longitud a lo largo, punto {} a {}",
    ),
    ("Height, point {} to {}", "Altura, punto {} a {}"),
    ("Radius of edge {}", "Radio del borde {}"),
    ("Angle, point {} to {}", "Ángulo, punto {} a {}"),
    ("Warming up", "Calentando"),
    ("Wedge angle", "Ángulo de la cuña"),
    (
        "What goes through a plane across the domain.",
        "Lo que atraviesa un plano a través del dominio.",
    ),
    ("Write interval", "Intervalo de escritura"),
    ("Writes every", "Escribe cada"),
    ("Written up to", "Escrito hasta"),
    ("{} has no internalField.", "{} no tiene internalField."),
    ("{} has no boundaryField.", "{} no tiene boundaryField."),
    (
        "{} is not in the {} folder.",
        "{} no está en la carpeta {}.",
    ),
    (
        "The {} folder holds no fields.",
        "La carpeta {} no contiene campos.",
    ),
    ("'{}' is not a number.", "«{}» no es un número."),
    (
        "{} must keep its form, like '{}'.",
        "{} debe conservar su forma, como «{}».",
    ),
    (
        "'{}' of {} is not written the way the editor reads; edit it in the file.",
        "«{}» en {} no está escrito como lo lee el editor; edítalo en el archivo.",
    ),
    ("the file", "el archivo"),
    (
        "'{}' cannot be set for {}.",
        "«{}» no se puede aplicar a {}.",
    ),
    (
        "The block of {} is not written the way the editor reads; edit it in the file.",
        "El bloque de {} no está escrito como lo lee el editor; edítalo en el archivo.",
    ),
    (
        "The condition type of {} is decided by the mesh.",
        "El tipo de condición de {} lo decide la malla.",
    ),
    ("Could not read {}: {}", "No se pudo leer {}: {}"),
    (
        "'{}' is written over several lines; edit it in the file.",
        "«{}» está escrito en varias líneas; edítalo en el archivo.",
    ),
    (
        "'{}' has no value to replace.",
        "«{}» no tiene un valor que reemplazar.",
    ),
    ("'{}' could not be edited.", "«{}» no se pudo editar."),
    ("{} needs a scheme.", "{} necesita un esquema."),
    (
        "{}: '{}' cannot be part of a scheme.",
        "{}: «{}» no puede formar parte de un esquema.",
    ),
    (
        "'{}/{}' is not a field of the case.",
        "«{}/{}» no es un campo del caso.",
    ),
    (
        "{} has {} values, but the mesh has {} cells.",
        "{} tiene {} valores, pero la malla tiene {} celdas.",
    ),
    (
        "{} has a value on each face, not on each cell.",
        "{} tiene un valor en cada cara, no en cada celda.",
    ),
    (
        "{} cannot be shown on the mesh: {}",
        "{} no se puede mostrar en la malla: {}",
    ),
    (
        "{} is not a vector field, so it has no flow lines.",
        "{} no es un campo vectorial, así que no tiene líneas de flujo.",
    ),
    ("axis {} is not x, y or z", "el eje {} no es x, y ni z"),
    (
        "the position of the section is not a number",
        "la posición de la sección no es un número",
    ),
    (
        "the engine stopped unexpectedly; the case was left as it was",
        "el motor se detuvo de forma inesperada; el caso quedó como estaba",
    ),
    (
        "The engine could not start: {}",
        "El motor no pudo arrancar: {}",
    ),
    (
        "{} of {} checks in a row",
        "{} de {} comprobaciones seguidas",
    ),
    (
        "{} cannot change while the case runs.",
        "{} no se puede cambiar mientras el caso se ejecuta.",
    ),
    ("{} — replaced on save", "{} — se reemplaza al guardar"),
    (
        "Needs {} in the time folder.",
        "Necesita {} en la carpeta de tiempo.",
    ),
    (
        "The {} needs three numbers.",
        "El {} necesita tres números.",
    ),
    ("point", "punto"),
    (
        "The number of points is between 1 and {}.",
        "El número de puntos está entre 1 y {}.",
    ),
    (
        "Flux out of all patches: {} (zero when what comes in goes out)",
        "Flujo de salida de todos los parches: {} (cero cuando lo que entra sale)",
    ),
    ("Not worked out: {}", "No se pudo calcular: {}"),
    ("{} in cell {}", "{} en la celda {}"),
    (
        "({} {} {}) is outside the mesh",
        "({} {} {}) está fuera de la malla",
    ),
    ("{} needs a number.", "{} necesita un número."),
    ("Section at {} {}", "Sección en {} {}"),
    (
        "The report is json, csv or html, not '{}'.",
        "El informe es json, csv o html, no «{}».",
    ),
    (
        "{} is not a report this build can read.",
        "{} no es un informe que esta versión pueda leer.",
    ),
    (
        "{} faces  ·  drag to turn, right-drag to slide, wheel to zoom, double-click to reset",
        "{} caras  ·  arrastra para girar, arrastra con el botón derecho para desplazar, rueda para ampliar, doble clic para restablecer",
    ),
    (
        "  ·  the mesh is larger than the viewer shows",
        "  ·  la malla es mayor de lo que muestra el visor",
    ),
    ("Solid", "Sólido"),
    ("The case has no solid.", "El caso no tiene sólido."),
    ("Conductivity", "Conductividad"),
    ("Heat generated", "Calor generado"),
    (
        "Run the case to see the solid's temperatures.",
        "Ejecuta el caso para ver las temperaturas del sólido.",
    ),
    ("Hottest", "Más caliente"),
    ("Mean", "Media"),
    ("Coldest", "Más frío"),
    ("Heat out", "Calor saliente"),
    ("Wall", "Pared"),
    ("Ready-made cases", "Casos preparados"),
    ("Laminar flow in a duct", "Flujo laminar en un conducto"),
    ("Lid-driven square box", "Caja cuadrada con tapa móvil"),
    ("Boundary layer on a plate", "Capa límite sobre una placa"),
    (
        "NACA 4-digit, any angle",
        "NACA de 4 cifras, cualquier ángulo",
    ),
    ("Compressible slot nozzle", "Tobera de ranura compresible"),
    ("Compressible, as a wedge", "Compresible, como una cuña"),
    ("Orifice into the open air", "Orificio al aire libre"),
    (
        "A duct wall you dimension",
        "Una pared de conducto que acotas",
    ),
    (
        "Outline with named edges",
        "Contorno con aristas con nombre",
    ),
    ("STL, OBJ, STEP, DXF…", "STL, OBJ, STEP, DXF…"),
    (
        "With Nodalia's own kernel",
        "Con el núcleo propio de Nodalia",
    ),
    ("All cases", "Todos los casos"),
    ("About this case", "Sobre este caso"),
    ("Where it is saved", "Dónde se guarda"),
    ("Sketch", "Croquis"),
    ("Solids", "Sólidos"),
    ("From an outline", "Desde un contorno"),
    ("Library", "Biblioteca"),
    ("Relations", "Relaciones"),
    ("Edge names", "Nombres de aristas"),
    (
        "inlet, outlet or symmetry; any other name is a wall.",
        "inlet, outlet o symmetry; cualquier otro nombre es una pared.",
    ),
    ("Edge {}", "Arista {}"),
    ("{} edges", "{} aristas"),
    ("{} points", "{} puntos"),
    ("{} constraints", "{} restricciones"),
    ("Dimensions", "Cotas"),
    ("The flow", "El flujo"),
    ("Measure", "Medir"),
    (
        "None yet: pick the Dimension tool and click two points.",
        "Ninguna aún: elige la herramienta Cota y pulsa dos puntos.",
    ),
    ("Fully defined", "Totalmente definido"),
    ("{} degrees of freedom", "{} grados de libertad"),
    ("{} features", "{} operaciones"),
    (
        "Add a shape from the ribbon to start the part.",
        "Añade una forma desde la cinta para empezar la pieza.",
    ),
    ("Tools", "Herramientas"),
    ("Engineering tools", "Herramientas de ingeniería"),
    ("Search tools", "Buscar herramientas"),
    ("No tool matches.", "Ninguna herramienta coincide."),
    ("Inputs", "Datos de entrada"),
    ("Reset values", "Restablecer los valores"),
    (
        "Closed-form and small-iteration engines, written for Vortia and checked against textbook tables.",
        "Motores de forma cerrada y de pocas iteraciones, escritos para Vortia y comprobados con tablas de referencia.",
    ),
    ("Features", "Operaciones"),
    ("Start", "Empezar"),
    ("Stress", "Tensiones"),
    ("Plane stress", "Tensión plana"),
    ("Plane strain", "Deformación plana"),
    (
        "A thin plate loaded in its own plane",
        "Una placa delgada cargada en su propio plano",
    ),
    (
        "A long body whose ends are held",
        "Un cuerpo largo con los extremos sujetos",
    ),
    ("Roller", "Apoyo móvil"),
    ("Force per area in x", "Fuerza por área en x"),
    ("Force per area in y", "Fuerza por área en y"),
    ("Poisson's ratio", "Coeficiente de Poisson"),
    ("Yield stress", "Límite elástico"),
    ("Block", "Bloque"),
    ("Length x", "Largo x"),
    ("Length y", "Largo y"),
    ("Height z", "Alto z"),
    (
        "Pick a face here or on the drawing to hold it or load it.",
        "Elige una cara aquí o en el dibujo para sujetarla o cargarla.",
    ),
    (
        "Pick a surface to hold it or load it. Drag to turn, Shift-drag to slide, scroll to zoom.",
        "Elige una superficie para sujetarla o cargarla. Arrastra para girar, Mayús + arrastrar para desplazar, rueda para acercar.",
    ),
    (
        "Pick a surface here or on the drawing to hold it or load it.",
        "Elige una superficie aquí o en el dibujo para sujetarla o cargarla.",
    ),
    ("Piece", "Pieza"),
    ("Surfaces", "Superficies"),
    ("Bottom end (z = 0)", "Extremo inferior (z = 0)"),
    ("Top end (z = depth)", "Extremo superior (z = canto)"),
    ("Force per area in z", "Fuerza por área en z"),
    ("Largest compression σ3", "Compresión máxima σ3"),
    ("Mass", "Masa"),
    ("Nodes", "Nudos"),
    ("Self weight", "Peso propio"),
    ("Elements", "Elementos"),
    ("Quadratic", "Cuadráticos"),
    ("Deformed shape", "Forma deformada"),
    ("deformation", "deformación"),
    ("magnification", "ampliación"),
    ("Auto", "Auto"),
    ("Show", "Mostrar"),
    ("Largest von Mises", "Von Mises máxima"),
    ("Largest tension σ1", "Tracción máxima σ1"),
    ("Largest compression σ2", "Compresión máxima σ2"),
    ("Largest displacement", "Desplazamiento máximo"),
    ("Safety factor", "Coeficiente de seguridad"),
    ("yields", "plastifica"),
    (
        "Drag the hole to move it. Pick a line to hold it or load it.",
        "Arrastra el agujero para moverlo. Elige una línea para sujetarla o cargarla.",
    ),
    (
        "Pick a line to hold it or load it.",
        "Elige una línea para sujetarla o cargarla.",
    ),
    ("movement enlarged", "movimiento ampliado"),
    ("vertical movement (mm)", "movimiento vertical (mm)"),
    ("horizontal movement (mm)", "movimiento horizontal (mm)"),
    (
        "The grey line is the load, as the movement it would cause if it acted slowly.",
        "La línea gris es la carga, como el movimiento que causaría si actuara despacio.",
    ),
    ("Load in time", "Carga en el tiempo"),
    ("Response", "Respuesta"),
    ("Rise time", "Tiempo de subida"),
    ("Frequency", "Frecuencia"),
    ("Pulse length", "Duración del pulso"),
    ("Damping", "Amortiguamiento"),
    ("Time followed", "Tiempo seguido"),
    ("Largest movement", "Mayor movimiento"),
    ("node", "nudo"),
    ("Amplification", "Amplificación"),
    ("Follow node", "Seguir el nudo"),
    ("Modes used", "Modos usados"),
    (
        "The lowest mode is at {} Hz: a force at that frequency makes it resonate.",
        "El modo más bajo está a {} Hz: una fuerza con esa frecuencia lo hace entrar en resonancia.",
    ),
    ("Fixed", "Empotrado"),
    ("Load", "Carga"),
    ("Young's modulus", "Módulo de Young"),
    (
        "Pick a line here or on the drawing to hold it or load it.",
        "Elige una línea aquí o en el dibujo para sujetarla o cargarla.",
    ),
    ("Acceleration", "Aceleración"),
    ("Applied forces", "Fuerzas aplicadas"),
    ("Average of {}", "Media de {}"),
    ("Beams, frames and trusses", "Vigas, pórticos y celosías"),
    ("CAD drawing", "Dibujo CAD"),
    ("Calculation", "Cálculo"),
    ("Cannot be read", "No se puede leer"),
    (
        "Changes apply at once and are kept for next time.",
        "Los cambios se aplican al momento y se guardan.",
    ),
    ("Changes not saved", "Cambios sin guardar"),
    ("Check the inputs", "Revisa los datos"),
    ("Colours", "Colores"),
    ("Diagram while drawing", "Diagrama al dibujar"),
    ("Drag", "Resistencia"),
    ("Elastic", "Elástico"),
    ("Figures", "Cifras"),
    ("Flux", "Flujo por las caras"),
    ("Forces and shape", "Esfuerzos y deformada"),
    ("From the Engineering suite", "De la suite de Ingeniería"),
    ("From the file", "Del archivo"),
    ("Geometry", "Geometría"),
    ("Good afternoon", "Buenas tardes"),
    ("Good evening", "Buenas noches"),
    ("Good morning", "Buenos días"),
    ("Heat flow", "Flujo de calor"),
    ("Air, water and gases", "Aire, agua y gases"),
    ("In the view", "En la vista"),
    ("In these modes along x", "En estos modos según x"),
    ("In these modes along y", "En estos modos según y"),
    ("In these modes along z", "En estos modos según z"),
    ("Keep", "Guardar"),
    ("Kind of study", "Tipo de estudio"),
    (
        "Linear elastic, with small displacements.",
        "Elástico lineal, con pequeños desplazamientos.",
    ),
    ("List", "Lista"),
    ("Lowest frequency", "Frecuencia más baja"),
    ("Mass imbalance", "Desequilibrio de masa"),
    ("Mass moved along x", "Masa movida según x"),
    ("Mass moved along y", "Masa movida según y"),
    ("Mass moved along z", "Masa movida según z"),
    ("Modified viscosity", "Viscosidad modificada"),
    ("Motion", "Movimiento"),
    ("New case from this mesh", "Caso nuevo con esta malla"),
    ("No mesh yet", "Aún sin malla"),
    ("None yet", "Aún no hay"),
    ("Not solved yet", "Aún sin resolver"),
    ("Nothing drawn yet", "Aún no hay nada dibujado"),
    ("On a member", "En una barra"),
    ("Parts in three dimensions", "Piezas en tres dimensiones"),
    ("Period", "Periodo"),
    ("Plane frames", "Pórticos planos"),
    ("Plates and flat sections", "Placas y secciones planas"),
    ("Pressure drop", "Caída de presión"),
    ("Quick calculations", "Cálculos rápidos"),
    ("Restore this page", "Restaurar esta página"),
    ("Save the residuals as CSV", "Guardar los residuos como CSV"),
    (
        "Second order against first",
        "Segundo orden frente al primero",
    ),
    ("Solved", "Resuelto"),
    ("Speed out", "Velocidad de salida"),
    ("Stability and motion", "Estabilidad y movimiento"),
    (
        "Start a study or pick up where you left off.",
        "Empieza un estudio o sigue donde lo dejaste.",
    ),
    ("Structure", "Estructura"),
    ("Temperature out", "Temperatura de salida"),
    ("Temperatures in a solid", "Temperaturas en un sólido"),
    ("The case has no walls.", "El caso no tiene paredes."),
    (
        "The equilibrium is found on the deformed shape, as slender frames need.",
        "El equilibrio se busca en la estructura deformada, como piden los pórticos esbeltos.",
    ),
    ("The outline is open", "El contorno está abierto"),
    (
        "This flow has no openings to compare.",
        "Este flujo no tiene aberturas que comparar.",
    ),
    ("Through {} openings, at {}", "Por {} aberturas, a {}"),
    ("To study in any of them", "Para cualquier estudio"),
    ("Today, {}", "Hoy, {}"),
    ("Turbulent diffusivity", "Difusividad turbulenta"),
    ("Turbulent dissipation", "Disipación turbulenta"),
    ("Turbulent energy", "Energía turbulenta"),
    ("Turbulent frequency", "Frecuencia turbulenta"),
    ("Turbulent viscosity", "Viscosidad turbulenta"),
    ("Worked out as you type", "Se calcula mientras escribes"),
    ("Written up to {}", "Escrito hasta {}"),
    ("Yesterday, {}", "Ayer, {}"),
    ("lift coefficient", "coeficiente de sustentación"),
    ("{} along {}", "{} a lo largo de {}"),
    ("{} at {}°", "{} a {}°"),
    ("{} elements", "{} elementos"),
    ("{} iterations", "{} iteraciones"),
    ("{} of {}", "{} de {}"),
    ("{} patches", "{} parches"),
    ("{} triangles", "{} triángulos"),
    ("{}, length", "{}, longitud"),
    ("Drawing", "Dibujo"),
    ("Text", "Texto"),
    ("Go to the geometry", "Ir a la geometría"),
    ("Bands", "Bandas"),
    ("Checking the mesh…", "Comprobando la malla…"),
    ("Contours", "Mapa de color"),
    ("Fit the view", "Encajar la vista"),
    ("Fit to the field", "Ajustar al campo"),
    ("Good", "Buena"),
    ("Largest cell (m³)", "Celda mayor (m³)"),
    ("Largest non-orthogonality", "Mayor no ortogonalidad"),
    ("Largest skewness", "Mayor oblicuidad"),
    ("Mean non-orthogonality", "No ortogonalidad media"),
    ("Not usable", "No válida"),
    ("Quality", "Calidad"),
    (
        "Run its mesher, or open a case that has one.",
        "Ejecuta su mallador o abre un caso que tenga malla.",
    ),
    ("Size in {}", "Tamaño en {}"),
    ("Smallest cell (m³)", "Celda menor (m³)"),
    ("Smooth", "Continuo"),
    (
        "The residuals appear as the solver reports each step.",
        "Los residuos aparecen según el solver informa de cada paso.",
    ),
    (
        "They are listed once the mesh is read.",
        "Se listan al leer la malla.",
    ),
    ("Usable", "Válida"),
    ("Openings", "Aberturas"),
    ("Your own geometry", "Tu propia geometría"),
    ("1 time step", "1 instante"),
    ("{} time steps", "{} instantes"),
];

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_table_has_no_repeated_english_line() {
        let mut keys: Vec<_> = ES.iter().map(|(en, _)| *en).collect();
        let n = keys.len();
        keys.sort_unstable();
        keys.dedup();
        assert_eq!(keys.len(), n);
        assert!(ES.iter().all(|(en, es)| !en.is_empty() && !es.is_empty()));
    }

    /// A line whose English text no longer appears in the source translates nothing.
    #[test]
    fn every_line_of_the_table_is_used_by_the_app() {
        fn sources(dir: &std::path::Path, text: &mut String) {
            let Ok(entries) = std::fs::read_dir(dir) else {
                return;
            };
            for entry in entries.flatten() {
                let path = entry.path();
                if path.is_dir() {
                    sources(&path, text);
                } else if path.extension().is_some_and(|e| e == "rs") && !path.ends_with("i18n.rs")
                {
                    text.push_str(&std::fs::read_to_string(&path).unwrap_or_default());
                }
            }
        }
        let mut text = String::new();
        sources(
            &std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src"),
            &mut text,
        );
        let unused: Vec<_> = ES
            .iter()
            .filter(|(en, _)| !text.contains(&format!("\"{en}\"")))
            .map(|(en, _)| *en)
            .collect();
        assert!(unused.is_empty(), "not in the source: {unused:?}");
    }

    /// The source of the app, one string per file, each cut where its tests begin.
    fn app_sources() -> Vec<(String, String)> {
        fn walk(dir: &std::path::Path, out: &mut Vec<(String, String)>) {
            let Ok(entries) = std::fs::read_dir(dir) else {
                return;
            };
            for entry in entries.flatten() {
                let path = entry.path();
                if path.is_dir() {
                    walk(&path, out);
                } else if path.extension().is_some_and(|e| e == "rs") && !path.ends_with("i18n.rs")
                {
                    let text = std::fs::read_to_string(&path).unwrap_or_default();
                    // A method only the tests call is not where they begin.
                    let live = text.split("#[cfg(test)]\nmod ").next().unwrap_or_default();
                    out.push((path.display().to_string(), live.to_owned()));
                }
            }
        }
        let mut out = Vec::new();
        walk(
            &std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src"),
            &mut out,
        );
        out
    }

    /// The string literal that starts at `rest` (after optional `&` and spaces), unescaped, and
    /// what follows it. `None` when `rest` does not start one or it uses an escape not handled.
    fn literal(rest: &str) -> Option<(String, &str)> {
        let rest = rest.trim_start().trim_start_matches('&').trim_start();
        let mut chars = rest.strip_prefix('"')?.char_indices();
        let mut text = String::new();
        while let Some((at, c)) = chars.next() {
            match c {
                '"' => return Some((text, rest.get(at + 2..)?)),
                '\\' => match chars.next()?.1 {
                    '"' => text.push('"'),
                    '\\' => text.push('\\'),
                    '\'' => text.push('\''),
                    'n' => text.push('\n'),
                    't' => text.push('\t'),
                    '\n' => {
                        // A line continuation swallows the next line's indentation.
                        while chars.clone().next().is_some_and(|(_, c)| c.is_whitespace()) {
                            chars.next();
                        }
                    }
                    _ => return None,
                },
                c => text.push(c),
            }
        }
        None
    }

    /// Every string literal given straight to `tr`/`trf`, with the file it is in.
    fn translated_literals() -> Vec<(String, String)> {
        let mut found = Vec::new();
        for (file, text) in app_sources() {
            for name in ["tr(", "trf("] {
                for (at, _) in text.match_indices(name) {
                    let before = text.get(..at).and_then(|t| t.chars().next_back());
                    if before.is_some_and(|c| c.is_alphanumeric() || c == '_') {
                        continue;
                    }
                    if let Some((english, _)) = text.get(at + name.len()..).and_then(literal) {
                        found.push((file.clone(), english));
                    }
                }
            }
        }
        found
    }

    /// A line passed to `tr` that the table does not know is shown in English to everyone who
    /// runs the app in Spanish.
    #[test]
    fn every_line_given_to_tr_has_a_spanish_row() {
        let known = spanish();
        let literals = translated_literals();
        assert!(
            literals.len() > 300,
            "the scan found {} lines",
            literals.len()
        );
        let missing: Vec<_> = literals
            .iter()
            .filter(|(_, en)| {
                en.chars().any(char::is_alphabetic) && !known.contains_key(en.as_str())
            })
            .map(|(file, en)| format!("{en:?} in {file}"))
            .collect();
        assert!(
            missing.is_empty(),
            "no Spanish row for:\n{}",
            missing.join("\n")
        );
    }

    /// Text built by `format!` and handed to a widget is English in every language: it goes
    /// through `trf` with its `{}` holes instead. The assistant's tools are not widgets: what they
    /// answer is read by the model, in English, and the model writes to the person in theirs.
    #[test]
    fn no_widget_is_given_english_prose_built_by_format() {
        let mut offenders = Vec::new();
        let for_the_model = |file: &str| {
            let tools = std::path::Path::new("app").join("assistant");
            std::path::Path::new(file)
                .with_extension("")
                .ancestors()
                .any(|p| p.ends_with(&tools))
        };
        for (file, text) in app_sources() {
            if for_the_model(&file) {
                continue;
            }
            for (at, _) in text.match_indices("format!(") {
                let Some((prose, _)) = text.get(at + "format!(".len()..).and_then(literal) else {
                    continue;
                };
                let mut bare = String::new();
                let mut depth = 0;
                for c in prose.chars() {
                    match c {
                        '{' => depth += 1,
                        '}' if depth > 0 => depth -= 1,
                        c if depth == 0 => bare.push(c),
                        _ => {}
                    }
                }
                let words = bare
                    .split(|c: char| !c.is_alphabetic() && c != '\'')
                    .filter(|w| {
                        w.chars().count() > 1
                            && w.chars().all(|c| c.is_ascii_lowercase() || c == '\'')
                    })
                    .count();
                let head = text.get(..at).unwrap_or_default().trim_end();
                let to_a_widget = [
                    "RichText::new(",
                    ".label(",
                    ".heading(",
                    ".button(",
                    "Err(",
                    "Failed(",
                    "Some(",
                ]
                .iter()
                .any(|opener| head.ends_with(opener));
                if words >= 3 && to_a_widget && !prose.contains('\n') {
                    offenders.push(format!("{prose:?} in {file}"));
                }
            }
        }
        assert!(
            offenders.is_empty(),
            "English prose built with format!, use trf:\n{}",
            offenders.join("\n")
        );
    }

    #[test]
    fn spanish_translates_what_it_knows_and_leaves_the_rest() {
        // The switch is process-wide, so the tests leave it alone.
        assert_eq!(translate(Lang::Es, "Run the case"), "Ejecutar el caso");
        assert_eq!(translate(Lang::Es, "Not in the table"), "Not in the table");
        assert_eq!(translate(Lang::En, "Run the case"), "Run the case");
    }

    #[test]
    fn holes_are_filled_in_order_whatever_the_language() {
        assert_eq!(trf("Saved to {}/{}.", &[&"a", &"b"]), "Saved to a/b.");
        assert_eq!(trf("Not in the table {}", &[&1]), "Not in the table 1");
        assert_eq!(trf("Saved to {}.", &[]), "Saved to .");
    }

    #[test]
    fn locale_tags_choose_the_language() {
        for (tag, lang) in [
            ("de-DE", Lang::De),
            ("de:en", Lang::De),
            ("pt_BR.UTF-8", Lang::PtBr),
            ("nn_NO", Lang::Nb),
            ("iw-IL", Lang::He),
            ("zh-CN", Lang::ZhHans),
            ("zh_TW.UTF-8", Lang::ZhHant),
            ("zh-Hans-HK", Lang::ZhHans),
            ("et-EE", Lang::En),
        ] {
            assert_eq!(Choice::System.resolve(Some(tag)), lang, "{tag}");
        }
        for choice in Choice::ALL {
            assert_eq!(Choice::from_key(choice.key()), Some(choice));
        }
    }

    #[test]
    fn every_catalog_translates_every_spanish_line() {
        for lang in Lang::ALL {
            if matches!(lang, Lang::En | Lang::Es) {
                continue;
            }
            let catalog = catalog(lang);
            assert_eq!(catalog.len(), spanish().len(), "{}", lang.code());
            for english in spanish().keys() {
                let text = catalog.get(english).copied().unwrap_or_default();
                assert!(!text.is_empty(), "{}: {english}", lang.code());
                assert_eq!(
                    text.matches("{}").count(),
                    english.matches("{}").count(),
                    "{}: {english}",
                    lang.code()
                );
            }
        }
    }

    #[test]
    fn the_system_language_picks_spanish_for_spanish() {
        assert_eq!(Choice::System.resolve(Some("es_ES.UTF-8")), Lang::Es);
        assert_eq!(Choice::System.resolve(Some("en_US.UTF-8")), Lang::En);
        assert_eq!(Choice::System.resolve(None), Lang::En);
        assert_eq!(Choice::Fixed(Lang::En).resolve(Some("es")), Lang::En);
        assert_eq!(Choice::Fixed(Lang::Es).resolve(None), Lang::Es);
    }
}
