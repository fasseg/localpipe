"""What the vision model is asked, and how its answer becomes a description for a training.

A LoRA learns what the descriptions do not mention. So they leave out what is always the same, and
name everything that shall stay changeable.
"""
import re

RULES = """\
You write captions for pictures that teach an image model. Answer with the caption and nothing else.
- Plain English, phrases separated by commas or one or two short sentences, 15 to 40 words in all.
- Only what is clearly visible. No guesses, no words about mood, feelings, beauty or quality.
- Never say what is missing, hidden or not visible, and never write "you" or "the viewer".
- Begin directly with what is there, never with "The image shows", "A picture of" or similar words.
- No line breaks, no lists, no quotation marks, no headings."""

QUESTIONS = {
    "character": """\
Write the caption for this picture of a character. Name these things, in this order:
1. Who it is in general, beginning with "a" or "an": a man, a woman, a boy, a girl, or the kind of \
animal or creature.
2. How much of the body is in the picture, for example full body, upper body, close-up of the face, \
or only the feet.
3. The side it is seen from: front view, three-quarter view, side view, or seen from behind.
4. The pose and what the arms and hands do.
5. The clothes with their colours, in a few words.
6. The place, or the background with its colour, and the light.
The image model already knows this character. So never mention the face, hair, beard, eyes, skin, \
age, expression or build.""",
    "object": """\
Write the caption for this picture of an object. Name these things, in this order:
1. The kind of object in one or two general words, for example "a chair". If somebody wears, holds or \
uses it, say so.
2. The side it is seen from, how close it is, and how it stands, lies or hangs.
3. What is around it, the place, or the background with its colour, and the light.
The image model already knows this object. So never mention the colour, material, shape, parts, \
pattern, age or condition of the object itself.""",
    "style": """\
Write the caption for this picture as if it were a real scene. Name who or what is there (a man, a \
woman, a dog, a house), what they look like and wear, what they do and from which side they are seen, \
the objects and their colours, the place, the background, and the light or time of day. Leave out \
small details, so that it stays below 40 words.
Never mention how the picture is made. Do not use words like photo, painting, drawing, render, 3D, \
cartoon, realistic, style, brush strokes or lines.""",
}

# Asked on its own, because the model forgets it or guesses at the end of a longer answer.
MEDIUM = """\
What kind of picture is this? Answer with one to three plain words and nothing else.
Most pictures are ordinary photos, also those with soft light, a plain background or a blurred one: \
then answer "photo". Only if it is clearly something else, name it, for example: 3d render, \
anime drawing, cartoon, oil painting, watercolour painting, pencil sketch."""
# What the medium of a picture must not become part of. A style is learned from the pictures alone.
WITH_MEDIUM = ("character", "object")

THOUGHT = re.compile(r"^.*</think>|<think>.*$", re.DOTALL)
BULLET = re.compile(r"^\s*(?:[-*•#>]+|\d+[.)])\s+")
MARKS = re.compile(r"\*\*|__|[*`]")
# The model likes to say what is not there. An image model would take that for a wish.
MISSING = re.compile(
    r"(?:(?:^|[,;]|(?<=[.!?]))\s*(?:(?:and|with|but)\s+)?|\s(?:and|with|but)\s+)"
    r"(?:there (?:is|are)\s+)?no\b[^,;.]*|,[^,;.]*\bnot visible\b[^,;.]*", re.IGNORECASE)
QUOTES = {'"': '"', "'": "'", "“": "”", "‘": "’", "«": "»"}
TECHNIQUE = (r"(?:digital|3d|cgi|computer[- ]generated|stylized|realistic|hand[- ]drawn|oil|acrylic|"
             r"watercolou?r|gouache|pencil|charcoal|ink|pastel|anime|manga|cartoon|comic|vector)")
WORK = r"(?:illustration|painting|drawing|sketch|artwork|rendering|render)"
PICTURE = (rf"(?:(?:close-up|detailed|{TECHNIQUE}) )*"
           rf"(?:image|picture|photo|photograph|scene|{WORK})")
# Has a question of its own. "beside an oil painting" is part of the scene and stays.
NAMED_MEDIUM = re.compile(
    rf",\s*(?:in (?:an? )?)?(?:{TECHNIQUE}[ -])+(?:style|{WORK})(?=\s*(?:[,.]|$))", re.IGNORECASE)
OPENINGS = [re.compile(pattern, re.IGNORECASE) for pattern in (
    r"(?:sure|certainly|of course|okay)\b[^:.!]*[:.!]\s*",
    r"here(?:'s| is| are)\b[^:]*:\s*",
    r"(?:caption|description|answer)\s*:\s*",
    rf"in (?:the|this) {PICTURE},?\s*(?:there (?:is|are)\s+)?",
    rf"(?:(?:the|this) {PICTURE}|it) (?:shows|depicts|features|displays|captures|presents|is of)\s+",
    rf"(?:this is )?an? {PICTURE} (?:of|showing|depicting|featuring)\s+",
)]


def without_openings(text):
    """Takes away what only leads up to the description. It can be several in a row."""
    before = None
    while text != before:
        before = text
        for opening in OPENINGS:
            text = opening.sub("", text, count=1) if opening.match(text) else text
    return text


def without_quotes(text):
    if len(text) > 1 and QUOTES.get(text[0]) == text[-1]:
        return text[1:-1].strip()
    return text


def whole_part(text):
    """The part of a text without an end that still makes sense."""
    ends = [found.end() for found in re.finditer(r"[.!?](?=\s|$)", text)]
    if ends:
        return text[:ends[-1]]
    return text.rpartition(",")[0] or text


def medium(answer):
    """Two or three words, or nothing for a photo and for an answer that makes no sense."""
    text = re.sub(r"^an? ", "", clean(answer).strip(" .!").lower())
    if re.search(r"\bphoto(?:graph)?\b|picture|image", text) or not 0 < len(text.split()) <= 3:
        return ""
    return text


def with_medium(text, name):
    """The LoRA shall not learn that its subject is always a drawing, so the description says it."""
    if not name or name in text.lower():
        return text
    return f"{text.rstrip(' .')}, {name}"


def clean(text, cut=False):
    """The bare description in one line. `cut` means that the answer was longer than allowed."""
    text = THOUGHT.sub("", text)
    lines = [MARKS.sub("", BULLET.sub("", line)).strip() for line in text.splitlines()]
    lines = [line for line in lines if line]
    # What was a list becomes one sentence.
    text = " ".join(line if line[-1] in ".,:;!?" else f"{line}," for line in lines[:-1])
    text = f"{text} {lines[-1]}" if lines else ""
    text = re.sub(r"\s+", " ", text).strip()
    text = without_quotes(without_openings(without_quotes(text)))
    if cut:
        text = whole_part(text)
    text = NAMED_MEDIUM.sub("", MISSING.sub("", text))
    text = re.sub(r"\s*\.(?:\s*\.)+", ".", text).strip(" ,;:")
    if not re.search(r"\w", text):
        return ""
    # It comes after the trigger word. "T-shirt" and "USB stick" stay as they are.
    return re.sub(r"^[A-Z](?=[a-z]|\s)", lambda letter: letter[0].lower(), text)
