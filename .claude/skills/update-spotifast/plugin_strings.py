"""Adds the strings of our own features, plugins and the local files page, to
spotifast's catalogs. Run it from the
spotifast folder once their code is in place. Safe to run again: a
string a catalog already has is left alone. When the wording in the source
changes, change them here with it."""
import glob, os, re, sys, textwrap
S=["Plugins","Connects to {hosts}","Controls playback","Reads the lyrics of the playing song","Sees the sound being played","Its permissions changed. Turn it on again to allow them.","Stopped: {error}","Can't be used: {error}","Plugins folder","Each plugin is a folder in here. A plugin runs its author's code, so turn on only those you trust."]
NOTE={1:"Translators: Keep {hosts} unchanged. It is a list of web addresses.",6:"Translators: Keep {error} unchanged. It is the original failure detail.",7:"Translators: Keep {error} unchanged. It is the original failure detail."}
T={
"de-DE":["Plugins","Verbindet sich mit {hosts}","Steuert die Wiedergabe","Liest den Text des laufenden Songs","Sieht den Ton, der gerade läuft","Seine Berechtigungen haben sich geändert. Schalte es wieder ein, um sie zu erlauben.","Angehalten: {error}","Kann nicht verwendet werden: {error}","Plugin-Ordner","Jedes Plugin ist ein Ordner hier drin. Ein Plugin führt den Code seines Autors aus, also schalte nur solche ein, denen du vertraust."],
"es":["Complementos","Se conecta a {hosts}","Controla la reproducción","Lee la letra de la canción que suena","Ve el sonido que se reproduce","Sus permisos han cambiado. Vuelve a activarlo para permitirlos.","Detenido: {error}","No se puede usar: {error}","Carpeta de complementos","Cada complemento es una carpeta de aquí. Un complemento ejecuta el código de su autor, así que activa solo aquellos en los que confíes."],
"fr":["Extensions","Se connecte à {hosts}","Contrôle la lecture","Lit les paroles du titre en cours","Voit le son en cours de lecture","Ses autorisations ont changé. Réactivez-la pour les accepter.","Arrêtée : {error}","Inutilisable : {error}","Dossier des extensions","Chaque extension est un dossier placé ici. Une extension exécute le code de son auteur : n’activez que celles en qui vous avez confiance."],
"it":["Plugin","Si connette a {hosts}","Controlla la riproduzione","Legge il testo del brano in riproduzione","Vede l'audio in riproduzione","Le sue autorizzazioni sono cambiate. Riattivalo per consentirle.","Interrotto: {error}","Non utilizzabile: {error}","Cartella dei plugin","Ogni plugin è una cartella qui dentro. Un plugin esegue il codice del suo autore, quindi attiva solo quelli di cui ti fidi."],
"ja":["プラグイン","{hosts} に接続します","再生を操作します","再生中の曲の歌詞を読み取ります","再生中の音を読み取ります","権限が変わりました。許可するには、もう一度オンにしてください。","停止しました: {error}","使用できません: {error}","プラグインフォルダー","プラグインはこのフォルダーの中のフォルダーです。プラグインは作者のコードを実行するため、信頼できるものだけをオンにしてください。"],
"ko":["플러그인","{hosts}에 연결합니다","재생을 제어합니다","재생 중인 곡의 가사를 읽습니다","재생 중인 소리를 봅니다","권한이 변경되었습니다. 허용하려면 다시 켜세요.","중지됨: {error}","사용할 수 없음: {error}","플러그인 폴더","각 플러그인은 이 안에 있는 폴더입니다. 플러그인은 만든 사람의 코드를 실행하므로 신뢰하는 것만 켜세요."],
"nl":["Plug-ins","Maakt verbinding met {hosts}","Bedient het afspelen","Leest de songtekst van het nummer dat speelt","Ziet het geluid dat wordt afgespeeld","De rechten zijn gewijzigd. Zet hem opnieuw aan om ze toe te staan.","Gestopt: {error}","Kan niet worden gebruikt: {error}","Plug-insmap","Elke plug-in is een map hierin. Een plug-in voert de code van de maker uit, dus zet alleen plug-ins aan die je vertrouwt."],
"pl":["Wtyczki","Łączy się z {hosts}","Steruje odtwarzaniem","Czyta tekst odtwarzanego utworu","Widzi odtwarzany dźwięk","Uprawnienia się zmieniły. Włącz wtyczkę ponownie, aby na nie zezwolić.","Zatrzymano: {error}","Nie można użyć: {error}","Folder wtyczek","Każda wtyczka to folder w tym miejscu. Wtyczka uruchamia kod swojego autora, więc włączaj tylko te, którym ufasz."],
"pt-BR":["Plugins","Conecta-se a {hosts}","Controla a reprodução","Lê a letra da música que está tocando","Vê o som que está tocando","As permissões mudaram. Ative-o novamente para permiti-las.","Parado: {error}","Não pode ser usado: {error}","Pasta de plugins","Cada plugin é uma pasta aqui dentro. Um plugin executa o código do seu autor, então ative apenas aqueles em que você confia."],
"pt-PT":["Plugins","Liga-se a {hosts}","Controla a reprodução","Lê a letra da música em reprodução","Vê o som em reprodução","As permissões mudaram. Ative-o novamente para as permitir.","Parado: {error}","Não pode ser usado: {error}","Pasta de plugins","Cada plugin é uma pasta aqui dentro. Um plugin executa o código do seu autor, por isso ative apenas aqueles em que confia."],
"ru":["Плагины","Подключается к {hosts}","Управляет воспроизведением","Читает текст играющей песни","Видит воспроизводимый звук","Разрешения изменились. Включите плагин снова, чтобы их предоставить.","Остановлен: {error}","Нельзя использовать: {error}","Папка плагинов","Каждый плагин — это папка внутри этой. Плагин выполняет код своего автора, поэтому включайте только те, которым доверяете."],
"sv":["Tillägg","Ansluter till {hosts}","Styr uppspelningen","Läser texten till låten som spelas","Ser ljudet som spelas","Behörigheterna har ändrats. Slå på tillägget igen för att tillåta dem.","Stoppat: {error}","Kan inte användas: {error}","Mapp för tillägg","Varje tillägg är en mapp här inne. Ett tillägg kör sin upphovspersons kod, så slå bara på dem du litar på."],
"tr":["Eklentiler","{hosts} adreslerine bağlanır","Çalmayı denetler","Çalan şarkının sözlerini okur","Çalınan sesi görür","İzinleri değişti. İzin vermek için yeniden açın.","Durduruldu: {error}","Kullanılamıyor: {error}","Eklentiler klasörü","Her eklenti buradaki bir klasördür. Eklentiler yazarının kodunu çalıştırır, bu yüzden yalnızca güvendiklerinizi açın."],
"uk":["Плагіни","З’єднується з {hosts}","Керує відтворенням","Читає текст пісні, що грає","Бачить звук, що відтворюється","Дозволи змінилися. Увімкніть плагін знову, щоб їх надати.","Зупинено: {error}","Не можна використати: {error}","Тека плагінів","Кожен плагін — це тека всередині цієї. Плагін виконує код свого автора, тому вмикайте лише ті, яким довіряєте."],
"zh-Hans":["插件","连接到 {hosts}","控制播放","读取正在播放的歌曲的歌词","读取正在播放的声音","它的权限已更改。请重新开启以允许这些权限。","已停止：{error}","无法使用：{error}","插件文件夹","每个插件都是此处的一个文件夹。插件会运行其作者的代码，因此请只开启您信任的插件。"],
"zh-Hant":["外掛程式","連線到 {hosts}","控制播放","讀取正在播放的歌曲的歌詞","讀取正在播放的聲音","它的權限已變更。請重新開啟以允許這些權限。","已停止：{error}","無法使用：{error}","外掛程式資料夾","每個外掛程式都是此處的一個資料夾。外掛程式會執行其作者的程式碼，因此請只開啟您信任的外掛程式。"],
"id":["Plugin","Terhubung ke {hosts}","Mengontrol pemutaran","Membaca lirik lagu yang sedang diputar","Melihat suara yang sedang diputar","Izinnya berubah. Aktifkan lagi untuk mengizinkannya.","Berhenti: {error}","Tidak dapat digunakan: {error}","Folder plugin","Setiap plugin adalah satu folder di sini. Plugin menjalankan kode pembuatnya, jadi aktifkan hanya yang Anda percayai."],
"vi":["Plugin","Kết nối với {hosts}","Điều khiển phát nhạc","Đọc lời của bài hát đang phát","Xem âm thanh đang phát","Các quyền đã thay đổi. Bật lại để cho phép.","Đã dừng: {error}","Không dùng được: {error}","Thư mục plugin","Mỗi plugin là một thư mục ở đây. Plugin chạy mã của tác giả, vì vậy chỉ bật những plugin bạn tin tưởng."],
}
# The local files page (src/local_files.rs): its strings, and where they are.
LOCAL=["Play the music files in a folder on this computer, and the local files your playlists list.", "MP3, MP4, M4P and FLAC files with tags show up here.", "Local files only play on this computer, with the built-in player", "Local files can't be added to playlists from Spotifast"]
LOCAL_T={
"de-DE":["Spielt die Musikdateien in einem Ordner auf diesem Computer ab, und die lokalen Dateien in deinen Playlists.", "Hier erscheinen MP3-, MP4-, M4P- und FLAC-Dateien mit Tags.", "Lokale Dateien werden nur auf diesem Computer mit dem integrierten Player abgespielt", "Lokale Dateien können aus Spotifast nicht zu Playlists hinzugefügt werden"],
"es":["Reproduce los archivos de música de una carpeta de este ordenador y los archivos locales de tus playlists.", "Aquí aparecen los archivos MP3, MP4, M4P y FLAC con etiquetas.", "Los archivos locales solo se reproducen en este ordenador, con el reproductor integrado", "No se pueden añadir archivos locales a playlists desde Spotifast"],
"fr":["Lit les fichiers musicaux d’un dossier de cet ordinateur, et les fichiers locaux de vos playlists.", "Les fichiers MP3, MP4, M4P et FLAC avec des tags apparaissent ici.", "Les fichiers locaux ne se lisent que sur cet ordinateur, avec le lecteur intégré", "Impossible d’ajouter des fichiers locaux aux playlists depuis Spotifast"],
"it":["Riproduce i file musicali di una cartella su questo computer e i file locali delle tue playlist.", "Qui compaiono i file MP3, MP4, M4P e FLAC con tag.", "I file locali si riproducono solo su questo computer, con il lettore integrato", "Non è possibile aggiungere file locali alle playlist da Spotifast"],
"ja":["このコンピューターのフォルダーにある音楽ファイルと、プレイリスト内のローカルファイルを再生します。", "タグ付きの MP3、MP4、M4P、FLAC ファイルがここに表示されます。", "ローカルファイルは、このコンピューターの内蔵プレーヤーでのみ再生できます", "Spotifast からローカルファイルをプレイリストに追加することはできません"],
"ko":["이 컴퓨터의 폴더에 있는 음악 파일과 플레이리스트의 로컬 파일을 재생합니다.", "태그가 있는 MP3, MP4, M4P, FLAC 파일이 여기에 표시됩니다.", "로컬 파일은 이 컴퓨터의 내장 플레이어로만 재생됩니다", "Spotifast에서는 로컬 파일을 플레이리스트에 추가할 수 없습니다"],
"nl":["Speelt de muziekbestanden in een map op deze computer af, en de lokale bestanden in je playlists.", "MP3-, MP4-, M4P- en FLAC-bestanden met tags verschijnen hier.", "Lokale bestanden spelen alleen op deze computer, met de ingebouwde speler", "Lokale bestanden kunnen niet vanuit Spotifast aan playlists worden toegevoegd"],
"pl":["Odtwarza pliki muzyczne z folderu na tym komputerze oraz pliki lokalne z Twoich playlist.", "Tutaj pojawiają się pliki MP3, MP4, M4P i FLAC z tagami.", "Pliki lokalne są odtwarzane tylko na tym komputerze, we wbudowanym odtwarzaczu", "Nie można dodawać plików lokalnych do playlist ze Spotifast"],
"pt-BR":["Toca os arquivos de música de uma pasta neste computador e os arquivos locais das suas playlists.", "Arquivos MP3, MP4, M4P e FLAC com tags aparecem aqui.", "Arquivos locais só tocam neste computador, com o player integrado", "Não é possível adicionar arquivos locais a playlists pelo Spotifast"],
"pt-PT":["Reproduz os ficheiros de música de uma pasta neste computador e os ficheiros locais das suas playlists.", "Os ficheiros MP3, MP4, M4P e FLAC com etiquetas aparecem aqui.", "Os ficheiros locais só são reproduzidos neste computador, com o leitor integrado", "Não é possível adicionar ficheiros locais a playlists a partir do Spotifast"],
"ru":["Воспроизводит музыкальные файлы из папки на этом компьютере и локальные файлы из ваших плейлистов.", "Здесь появятся файлы MP3, MP4, M4P и FLAC с тегами.", "Локальные файлы воспроизводятся только на этом компьютере, во встроенном плеере", "Локальные файлы нельзя добавить в плейлисты из Spotifast"],
"sv":["Spelar musikfilerna i en mapp på den här datorn och de lokala filerna i dina spellistor.", "MP3-, MP4-, M4P- och FLAC-filer med taggar visas här.", "Lokala filer spelas bara på den här datorn, med den inbyggda spelaren", "Lokala filer kan inte läggas till i spellistor från Spotifast"],
"tr":["Bu bilgisayardaki bir klasörde bulunan müzik dosyalarını ve çalma listelerinizdeki yerel dosyaları çalar.", "Etiketli MP3, MP4, M4P ve FLAC dosyaları burada görünür.", "Yerel dosyalar yalnızca bu bilgisayarda, yerleşik oynatıcıyla çalınır", "Yerel dosyalar Spotifast'ten çalma listelerine eklenemez"],
"uk":["Відтворює музичні файли з папки на цьому комп’ютері та локальні файли з ваших плейлистів.", "Тут з’являться файли MP3, MP4, M4P і FLAC з тегами.", "Локальні файли відтворюються лише на цьому комп’ютері, у вбудованому плеєрі", "Локальні файли не можна додати до плейлистів зі Spotifast"],
"zh-Hans":["播放此电脑上某个文件夹中的音乐文件，以及歌单中的本地文件。", "带有标签的 MP3、MP4、M4P 和 FLAC 文件会显示在这里。", "本地文件只能在此电脑上使用内置播放器播放", "无法从 Spotifast 将本地文件添加到歌单"],
"zh-Hant":["播放這部電腦上某個資料夾中的音樂檔案，以及播放清單中的本機檔案。", "帶有標籤的 MP3、MP4、M4P 和 FLAC 檔案會顯示在這裡。", "本機檔案只能在這部電腦上使用內建播放器播放", "無法從 Spotifast 將本機檔案加入播放清單"],
"id":["Putar file musik dalam folder di komputer ini, dan file lokal yang tercantum di playlist Anda.","File MP3, MP4, M4P, dan FLAC yang memiliki tag muncul di sini.","File lokal hanya diputar di komputer ini, dengan pemutar bawaan","File lokal tidak dapat ditambahkan ke playlist dari Spotifast"],
"vi":["Phát các tệp nhạc trong một thư mục trên máy tính này và các tệp cục bộ có trong danh sách phát của bạn.","Các tệp MP3, MP4, M4P và FLAC có thẻ sẽ hiện ở đây.","Tệp cục bộ chỉ phát trên máy tính này, bằng trình phát tích hợp","Không thể thêm tệp cục bộ vào danh sách phát từ Spotifast"],
}
assert len(S) == 10 and all(len(t) == 10 for t in T.values()) and T.keys() == LOCAL_T.keys()
S += LOCAL
for k, v in LOCAL_T.items(): T[k] += v
FILE = {0: "src/ui/settings.rs", 10: "src/ui/settings.rs", 11: "src/ui/collection.rs", 12: "src/app.rs", 13: "src/app.rs"}
def where(i): return FILE.get(i, "src/ui/plugins.rs")
def width(s): return sum(2 if ord(c)>0x2e80 else 1 for c in s)
def field(k,v):
    q=v.replace('\\','\\\\').replace('"','\\"')
    if width(f'{k} "{q}"')<=79: return f'{k} "{q}"\n'
    parts=re.findall(r'\S+\s*|\s+',q); out=[];cur=''
    toks=[]
    for p in parts:
        toks+= list(p) if width(p)>40 else [p]
    for p in toks:
        if cur and width(cur+p)>77: out.append(cur);cur=''
        cur+=p
    out.append(cur)
    return f'{k} ""\n'+''.join(f'"{x}"\n' for x in out)
def line(s, f):
    for i, l in enumerate(open(f, encoding='utf-8')):
        if '"' + s + '"' in l: return i + 1
    return None
def entry(i,tr):
    f=where(i)
    e=''
    if i in NOTE: e+=''.join('#. '+x+'\n' for x in textwrap.wrap(NOTE[i],76))
    at=line(S[i],f)
    e+=f'#: {f}:{at}\n' if at else f'#: {f}\n'
    return e+field('msgid',S[i])+field('msgstr',tr)
for i, s in enumerate(S):
    f = where(i)
    if line(s, f) is None and s not in re.sub(r'\\\n\s*', '', open(f, encoding='utf-8').read()):
        sys.exit(f'{f} no longer says {s!r}: update this script')
missing = []
for f in sorted(glob.glob('assets/i18n/*.po*')):
    s = open(f, encoding='utf-8', newline='').read()
    crlf = '\r\n' in s
    s = s.replace('\r\n', '\n')
    name = os.path.basename(f).rsplit('.', 1)[0]
    if f.endswith('.pot'): tr = [''] * len(S)
    elif name in T: tr = T[name]
    else:
        missing.append(name); continue
    # As the file has it, however its lines are wrapped.
    has = {eval(re.sub(r'"\n"', '', m)) for m in re.findall(r'^msgid ((?:".*"\n)+)', s, re.M)}
    new = [i for i in range(len(S)) if S[i] not in has]
    if 0 in new:
        at = s.find('msgid "Storage"')
        at = s.rindex('\n\n', 0, at) + 2 if at > 0 else len(s)
        s = s[:at].rstrip('\n') + '\n\n' + entry(0, tr[0]) + '\n' + s[at:]
    rest = [entry(i, tr[i]) for i in new if i]
    if rest: s = s.rstrip('\n') + '\n\n' + '\n'.join(rest)
    if new: open(f, 'w', encoding='utf-8', newline='').write(s.replace('\n', '\r\n') if crlf else s)
    print(f'{name}: {len(new)} added')
if missing: print('NO TRANSLATIONS HERE FOR:', ', '.join(missing), '(add them to T)')
