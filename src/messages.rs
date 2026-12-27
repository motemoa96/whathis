//! 오류를 사용자 안내로 바꾸는 표. 네 언어를 한 줄에 모아 두어 하나만 빠질 수 없다.
//! 서버가 보낸 본문, 키, 파일의 값과 실제 경로는 어떤 문구에도 넣지 않는다.

use crate::foundation::compat::AnswerError;
use crate::foundation::config::LoadError;
use crate::foundation::connections::{FileError, FileProblem};
use crate::foundation::error::{AppError, HalfRemoved};
use crate::foundation::http::{AddressError, StreamError, TransportError};
use crate::foundation::program::ProgramError;
use crate::foundation::secrets::StoreError;
use crate::foundation::state::{kept_name, FileIssue, StateError, CREDENTIALS_FILE};
use crate::i18n::UiLang;

/// 한국어, 영어, 일본어, 중국어 순서
type Texts = [&'static str; 4];

fn pick(lang: UiLang, texts: Texts) -> String {
    texts[lang.index()].to_string()
}

const CHECK_ADDRESS: Texts = [
    "서버 주소와 모델 ID를 확인하세요. 주소 예시  http://127.0.0.1:11434/v1",
    "Check the server address and model ID. Example address:  http://127.0.0.1:11434/v1",
    "サーバーのアドレスとモデル ID を確認してください。アドレスの例  http://127.0.0.1:11434/v1",
    "请检查服务器地址和模型 ID。地址示例  http://127.0.0.1:11434/v1",
];

impl AppError {
    pub fn text(&self, lang: UiLang) -> String {
        let texts = match self {
            AppError::File(issue) => return issue.text(lang),
            AppError::Program(e) => return e.text(lang),
            AppError::KeyStore(e) => return e.text(lang),
            AppError::SettingsFile(e) => return e.text(lang),
            AppError::Answer(e) => return e.text(lang),
            AppError::Transport(e) => return e.text(lang),
            AppError::Status(code) => {
                let texts = [
                    "서버가 예상하지 못한 응답을 보냈습니다.",
                    "The server sent an unexpected response.",
                    "サーバーから予期しない応答がありました。",
                    "服务器返回了意外的响应。",
                ];
                return format!("{} (HTTP {code})", pick(lang, texts));
            }
            AppError::NotSelected => [
                "사용할 연결을 먼저 선택하세요.",
                "Choose a connection first.",
                "使用する接続を先に選択してください。",
                "请先选择要使用的连接。",
            ],
            AppError::AddressOrModel => CHECK_ADDRESS,
            AppError::ProgramOrModel => [
                "실행할 프로그램과 모델 ID를 입력하고 적용하세요.",
                "Enter the program to run and the model ID, then apply them.",
                "実行するプログラムとモデル ID を入力して適用してください。",
                "请输入要运行的程序和模型 ID，然后应用。",
            ],
            AppError::NoticeNeeded => [
                "처음 안내를 확인하기 전에는 연결을 쓸 수 없습니다.",
                "You can use a connection after you accept the first-run notice.",
                "最初の案内を確認するまで接続は使えません。",
                "确认首次说明之前无法使用连接。",
            ],
            AppError::NotApproved => [
                "이 연결로 보내는 데 동의하지 않아 아무것도 보내거나 실행하지 않았습니다.",
                "Nothing was sent or run because you have not agreed to use this connection.",
                "この接続の使用に同意していないため、何も送信も実行もしていません。",
                "您尚未同意使用此连接，因此未发送或运行任何内容。",
            ],
            AppError::KeyUnusable => [
                "저장한 키를 이 주소에 쓸 수 없어 보내지 않습니다. 연결 설정에서 키를 다시 입력하거나 지우세요.",
                "The saved key cannot be used for this address, so nothing is sent. Enter the key again or delete it in the connection settings.",
                "保存したキーはこのアドレスに使えないため送信しません。接続設定でキーを入力し直すか削除してください。",
                "已保存的密钥不能用于此地址，因此不会发送。请在连接设置中重新输入或删除密钥。",
            ],
            AppError::KeyNotDetached => [
                "주소는 저장했지만 이전 키를 떼어 내지 못해 전송을 잠갔습니다. [키 지우기]를 누르세요.",
                "The address was saved, but the old key could not be detached, so sending is locked. Press [Delete key].",
                "アドレスは保存しましたが、以前のキーを切り離せなかったため送信を止めています。[キーを削除] を押してください。",
                "地址已保存，但无法解除旧密钥，因此已锁定发送。请按 [删除密钥]。",
            ],
            AppError::ModelHasKey => [
                "모델 ID에 키가 들어 있어 보내거나 적용하지 않습니다. 모델 ID를 먼저 바꾸세요. 노출됐으면 키를 교체하세요.",
                "The model ID contains your key, so it is not sent or applied. Change the model ID first. If the key was exposed, replace it.",
                "モデル ID にキーが含まれているため、送信も適用もしません。先にモデル ID を変更してください。漏れた場合はキーを交換してください。",
                "模型 ID 中包含密钥，因此不会发送或应用。请先更改模型 ID。如已泄露，请更换密钥。",
            ],
            AppError::KeyEmpty => [
                "저장할 키를 입력하세요.",
                "Enter the key to save.",
                "保存するキーを入力してください。",
                "请输入要保存的密钥。",
            ],
            AppError::KeyInvalid => [
                "키에 쓸 수 없는 문자가 있거나 키가 너무 깁니다.",
                "The key is too long or contains characters that cannot be used.",
                "キーが長すぎるか、使えない文字が含まれています。",
                "密钥过长或包含无法使用的字符。",
            ],
            AppError::AddressNotApplied => [
                "주소를 먼저 적용한 뒤 키를 저장하세요.",
                "Apply the address first, then save the key.",
                "先にアドレスを適用してからキーを保存してください。",
                "请先应用地址，再保存密钥。",
            ],
            AppError::RevokeNotSaved => [
                "지금은 전송을 막았지만 저장하지 못했습니다. 다시 시작하면 동의가 남아 있을 수 있으니 다시 철회하세요.",
                "Sending is blocked for now, but this could not be saved. Your consent may still be there after a restart, so withdraw it again.",
                "今は送信を止めましたが、保存できませんでした。再起動すると同意が残っている場合があるため、もう一度取り消してください。",
                "目前已阻止发送，但未能保存。重新启动后同意可能仍然存在，请再次撤回。",
            ],
            AppError::Image => [
                "선택 영역을 이미지로 바꾸지 못했습니다.",
                "The selected region could not be turned into an image.",
                "選択範囲を画像に変換できませんでした。",
                "无法将所选区域转换为图像。",
            ],
            AppError::Unauthorized => [
                "서버가 인증을 요구하거나 키를 거부했습니다. 연결 설정을 확인하세요.",
                "The server requires a key or rejected it. Check the connection settings.",
                "サーバーが認証を求めているか、キーを拒否しました。接続設定を確認してください。",
                "服务器要求验证或拒绝了密钥。请检查连接设置。",
            ],
            AppError::Forbidden => [
                "서버가 이 요청을 허용하지 않았습니다. 키의 권한을 확인하세요.",
                "The server did not allow this request. Check what the key is allowed to do.",
                "サーバーがこの要求を許可しませんでした。キーの権限を確認してください。",
                "服务器不允许此请求。请检查密钥的权限。",
            ],
            AppError::RateLimited => [
                "서버의 사용량 한도에 도달했습니다. 사용량을 확인하고 잠시 뒤 다시 시도하세요.",
                "The server's usage limit was reached. Check your usage and try again later.",
                "サーバーの使用量上限に達しました。使用量を確認し、しばらくしてからやり直してください。",
                "已达到服务器的用量上限。请检查用量，稍后再试。",
            ],
            AppError::TooLarge => [
                "더 작은 영역을 선택하세요.",
                "Select a smaller region.",
                "もっと小さい範囲を選択してください。",
                "请选择更小的区域。",
            ],
            AppError::BadRequest => [
                "요청 형식을 확인하세요.",
                "The server did not accept the request format.",
                "要求の形式を確認してください。",
                "请检查请求格式。",
            ],
            AppError::NotFound => [
                "주소와 모델 ID를 확인하세요.",
                "Check the address and model ID.",
                "アドレスとモデル ID を確認してください。",
                "请检查地址和模型 ID。",
            ],
            AppError::NoImageInput => [
                "이 모델은 화면 이미지를 읽을 수 없습니다. 이미지 입력을 지원하는 모델을 선택하세요.",
                "This model cannot read images. Choose a model that supports image input.",
                "このモデルは画面の画像を読み取れません。画像入力に対応したモデルを選択してください。",
                "此模型无法读取屏幕图像。请选择支持图像输入的模型。",
            ],
            AppError::OptionRefused => [
                "서버의 생성 옵션 설정을 확인하세요.",
                "Check the generation options on the server.",
                "サーバーの生成オプションの設定を確認してください。",
                "请检查服务器的生成选项设置。",
            ],
            AppError::NotStreaming => [
                "이 연결은 SSE 스트리밍이 필요합니다. 서버의 스트리밍 지원을 확인하세요.",
                "This connection needs SSE streaming. Check that the server supports it.",
                "この接続には SSE ストリーミングが必要です。サーバーの対応状況を確認してください。",
                "此连接需要 SSE 流式传输。请检查服务器是否支持。",
            ],
            AppError::Server => [
                "서버에서 오류가 났습니다. 서버 상태를 확인하세요.",
                "The server reported an error. Check the server.",
                "サーバーでエラーが発生しました。サーバーの状態を確認してください。",
                "服务器发生错误。请检查服务器状态。",
            ],
            AppError::LocalServer => [
                "로컬 서버에 연결할 수 없습니다. 다른 서버로 전송하지 않았습니다.",
                "Could not connect to the local server. Nothing was sent to any other server.",
                "ローカルサーバーに接続できません。ほかのサーバーには送信していません。",
                "无法连接到本地服务器。未发送到其他服务器。",
            ],
            AppError::NoModelList => [
                "목록을 불러올 수 없습니다. 모델 ID를 직접 입력하세요.",
                "The list could not be loaded. Type the model ID yourself.",
                "一覧を読み込めません。モデル ID を直接入力してください。",
                "无法加载列表。请直接输入模型 ID。",
            ],
            AppError::ModelListRefused => [
                "목록 조회 권한을 확인하거나 모델 ID를 직접 입력하세요.",
                "Check whether you may list models, or type the model ID yourself.",
                "一覧を取得する権限を確認するか、モデル ID を直接入力してください。",
                "请检查列出模型的权限，或直接输入模型 ID。",
            ],
            AppError::NotRemoved(e) if **e == AppError::ModelHasKey => [
                "모델 ID에 키가 들어 있어 연결을 지우지 않았습니다. 모델 ID를 바꾸고 [적용]을 누른 뒤 [삭제]를 다시 누르세요. 노출됐으면 키를 교체하세요.",
                "The connection was not deleted because the model ID contains your key. Change the model ID, press [Apply], then press [Delete] again. If the key was exposed, replace it.",
                "モデル ID にキーが含まれているため、接続を削除していません。モデル ID を変更して [適用] を押し、[削除] をもう一度押してください。漏れた場合はキーを交換してください。",
                "模型 ID 中包含密钥，因此未删除连接。请更改模型 ID 并按 [应用]，然后再次按 [删除]。如已泄露，请更换密钥。",
            ],
            AppError::NotRemoved(e) => {
                let texts = [
                    "연결을 지우지 않았습니다. {why} 해결되면 [삭제]를 다시 누르세요.",
                    "The connection was not deleted. {why} Then press [Delete] again.",
                    "接続を削除していません。{why}解決したら [削除] をもう一度押してください。",
                    "未删除连接。{why}解决后请再次按 [删除]。",
                ];
                return pick(lang, texts).replace("{why}", &e.text(lang));
            }
            AppError::HalfRemoved(HalfRemoved::AtSettings) => [
                "키는 지웠지만 설정을 저장하지 못해 연결이 남아 있습니다. 잠시 뒤 [삭제]를 다시 누르세요.",
                "The key was deleted, but the settings could not be saved, so the connection is still here. Press [Delete] again in a moment.",
                "キーは削除しましたが、設定を保存できず接続が残っています。しばらくしてから [削除] をもう一度押してください。",
                "密钥已删除，但无法保存设置，因此连接仍然保留。请稍后再次按 [删除]。",
            ],
            AppError::HalfRemoved(HalfRemoved::AtModels { key: true }) => [
                "키는 지웠지만 모델 목록을 지우지 못해 연결이 남아 있습니다. 잠시 뒤 [삭제]를 다시 누르세요.",
                "The key was deleted, but the model list could not be, so the connection is still here. Press [Delete] again in a moment.",
                "キーは削除しましたが、モデル一覧を削除できず接続が残っています。しばらくしてから [削除] をもう一度押してください。",
                "密钥已删除，但无法删除模型列表，因此连接仍然保留。请稍后再次按 [删除]。",
            ],
            AppError::HalfRemoved(HalfRemoved::AtModels { key: false }) => [
                "모델 목록을 지우지 못해 연결을 그대로 두었습니다. 잠시 뒤 [삭제]를 다시 누르세요.",
                "The model list could not be deleted, so the connection was left as it was. Press [Delete] again in a moment.",
                "モデル一覧を削除できないため、接続はそのままです。しばらくしてから [削除] をもう一度押してください。",
                "无法删除模型列表，因此连接保持原样。请稍后再次按 [删除]。",
            ],
            AppError::HalfRemoved(HalfRemoved::AtFile { key: true }) => [
                "키와 모델 목록은 지웠지만 연결 파일을 지우지 못해 연결이 남아 있습니다. 잠시 뒤 [삭제]를 다시 누르세요.",
                "The key and the model list were deleted, but the connection file could not be, so the connection is still here. Press [Delete] again in a moment.",
                "キーとモデル一覧は削除しましたが、接続ファイルを削除できず接続が残っています。しばらくしてから [削除] をもう一度押してください。",
                "密钥和模型列表已删除，但无法删除连接文件，因此连接仍然保留。请稍后再次按 [删除]。",
            ],
            AppError::HalfRemoved(HalfRemoved::AtFile { key: false }) => [
                "모델 목록은 지웠지만 연결 파일을 지우지 못해 연결이 남아 있습니다. 잠시 뒤 [삭제]를 다시 누르세요.",
                "The model list was deleted, but the connection file could not be, so the connection is still here. Press [Delete] again in a moment.",
                "モデル一覧は削除しましたが、接続ファイルを削除できず接続が残っています。しばらくしてから [削除] をもう一度押してください。",
                "模型列表已删除，但无法删除连接文件，因此连接仍然保留。请稍后再次按 [删除]。",
            ],
            AppError::HalfRemoved(HalfRemoved::AtSelection) => [
                "연결은 지웠지만 설정을 저장하지 못했습니다. 잠시 뒤 [삭제]를 다시 누르거나 다른 연결을 고르세요.",
                "The connection was deleted, but the settings could not be saved. Press [Delete] again in a moment, or choose another connection.",
                "接続は削除しましたが、設定を保存できませんでした。しばらくしてから [削除] をもう一度押すか、別の接続を選んでください。",
                "连接已删除，但无法保存设置。请稍后再次按 [删除]，或选择其他连接。",
            ],
            AppError::Superseded => [
                "연결 설정이 바뀌어 요청을 취소했습니다.",
                "The request was cancelled because the connection settings changed.",
                "接続設定が変わったため要求を取り消しました。",
                "连接设置已更改，请求已取消。",
            ],
            AppError::Interrupted => [
                "요청이 중단되었습니다. 다시 시도하세요.",
                "The request was interrupted. Try again.",
                "要求が中断されました。もう一度お試しください。",
                "请求已中断。请重试。",
            ],
        };
        pick(lang, texts)
    }
}

impl FileError {
    pub fn text(self, lang: UiLang) -> String {
        let file = ["연결 파일", "Connection file", "接続ファイル", "连接文件"];
        let mut place = pick(lang, file);
        if let Some(n) = self.line {
            place += &match lang {
                UiLang::Ko => format!(" {n}번째 줄"),
                UiLang::En => format!(" line {n}"),
                UiLang::Ja => format!(" {n} 行目"),
                UiLang::Zh => format!(" 第 {n} 行"),
            };
        }
        if let Some(item) = self.item {
            place += &format!(" \"{item}\"");
        }
        format!("{place}: {}", self.problem.text(lang))
    }
}

impl FileProblem {
    fn text(self, lang: UiLang) -> String {
        let texts = match self {
            FileProblem::Address(e) => return e.text(lang),
            FileProblem::File(FileIssue::Unreadable) => [
                "파일을 읽을 수 없습니다.",
                "The file cannot be read.",
                "ファイルを読み取れません。",
                "无法读取文件。",
            ],
            FileProblem::File(FileIssue::Linked) => [
                "다른 위치로 연결된 파일은 사용하지 않습니다.",
                "A file linked to another location is not used.",
                "別の場所にリンクされたファイルは使いません。",
                "不使用链接到其他位置的文件。",
            ],
            FileProblem::File(FileIssue::TooLarge) => [
                "파일이 너무 큽니다.",
                "The file is too large.",
                "ファイルが大きすぎます。",
                "文件过大。",
            ],
            FileProblem::File(FileIssue::Changed) => [
                "다른 프로그램이 파일을 바꿔 저장하지 않았습니다. 다시 불러오세요.",
                "Another program changed the file, so nothing was saved. Reload it.",
                "ほかのプログラムがファイルを変更したため保存しませんでした。再読み込みしてください。",
                "其他程序更改了文件，因此未保存。请重新加载。",
            ],
            FileProblem::File(FileIssue::Deleted) => [
                "다른 프로그램이 파일을 지웠습니다. 다시 불러오세요.",
                "Another program deleted the file. Reload it.",
                "ほかのプログラムがファイルを削除しました。再読み込みしてください。",
                "其他程序删除了文件。请重新加载。",
            ],
            FileProblem::File(FileIssue::Unfinished) => [
                "저장을 마치지 못했습니다. 이 파일과, 이 이름 뒤에 .whathis-kept가 붙은 파일의 내용과 접근 권한을 확인하세요. 맞는 파일을 원래 이름으로 두고 다시 불러오세요.",
                "Saving did not finish. Check the content and permissions of this file and of any file with .whathis-kept after its name. Give the right one the original name, then reload.",
                "保存を完了できませんでした。このファイルと、名前の後に .whathis-kept が付いたファイルの内容とアクセス許可を確認し、正しい方を元の名前にして再読み込みしてください。",
                "保存未完成。请检查此文件以及名称后带有 .whathis-kept 的文件的内容和访问权限，将正确的文件改为原名后重新加载。",
            ],
            FileProblem::File(FileIssue::WriteFailed) => [
                "저장하지 못했습니다. 파일은 그대로 두었습니다.",
                "Could not save. The file was left as it was.",
                "保存できませんでした。ファイルはそのままです。",
                "保存失败。文件保持原样。",
            ],
            FileProblem::NotUtf8 => [
                "UTF-8이 아닌 글자가 있습니다.",
                "There are characters that are not UTF-8.",
                "UTF-8 ではない文字があります。",
                "包含非 UTF-8 字符。",
            ],
            FileProblem::Syntax => [
                "JSON 형식이 아닙니다.",
                "This is not valid JSON.",
                "JSON の形式ではありません。",
                "不是有效的 JSON 格式。",
            ],
            FileProblem::Value => [
                "값이 없거나 쓸 수 없는 값입니다.",
                "The value is missing or cannot be used.",
                "値がないか、使えない値です。",
                "缺少该值或该值无法使用。",
            ],
            FileProblem::Unknown => [
                "규격에 없는 항목이 있습니다. 항목 이름을 확인하세요.",
                "There is an entry that is not in the format. Check the entry names.",
                "規格にない項目があります。項目名を確認してください。",
                "包含规范中没有的项目。请检查项目名称。",
            ],
            FileProblem::Credential => [
                "키는 이 파일에 적을 수 없습니다. 직접 키를 지우고 다시 불러온 뒤 설정에서 입력하세요. 노출됐으면 키를 교체하세요.",
                "Keys are not allowed in this file. Delete the key yourself, reload, then enter it in Settings. If it was exposed, replace the key.",
                "このファイルにキーは書けません。自分でキーを消して再読み込みし、設定で入力してください。漏れた場合はキーを交換してください。",
                "此文件中不能写入密钥。请自行删除密钥并重新加载，然后在设置中输入。如已泄露，请更换密钥。",
            ],
            FileProblem::QuestionInArgs => [
                "질문이나 이미지 내용은 실행 인수로 넘길 수 없습니다. 인수에는 {model}과 {image_path}만 쓰세요.",
                "Questions and image data cannot be passed as arguments. Use only {model} and {image_path} there.",
                "質問や画像の内容は引数で渡せません。引数には {model} と {image_path} だけを使ってください。",
                "问题和图像内容不能作为参数传递。参数中只能使用 {model} 和 {image_path}。",
            ],
            FileProblem::NoQuestion => [
                "질문이 들어갈 {prompt} 자리가 없습니다.",
                "There is no {prompt} for the question.",
                "質問が入る {prompt} がありません。",
                "缺少用于放入问题的 {prompt}。",
            ],
            FileProblem::NoImage => [
                "이미지가 들어갈 {image_path}나 {image_base64} 자리가 없습니다.",
                "There is no {image_path} or {image_base64} for the image.",
                "画像が入る {image_path} か {image_base64} がありません。",
                "缺少用于放入图像的 {image_path} 或 {image_base64}。",
            ],
            FileProblem::Locked => [
                "파일 오류를 고치고 다시 불러오세요.",
                "Fix the error in the file and reload it.",
                "ファイルのエラーを直してから再読み込みしてください。",
                "请修正文件中的错误后重新加载。",
            ],
        };
        pick(lang, texts)
    }
}

impl ProgramError {
    pub fn text(&self, lang: UiLang) -> String {
        let texts = match self {
            ProgramError::NotFound => [
                "프로그램을 찾을 수 없습니다. .exe 파일의 전체 경로를 적으세요. 배치 파일은 실행하지 않습니다.",
                "The program was not found. Enter the full path of an .exe file. Batch files are not run.",
                "プログラムが見つかりません。.exe ファイルの完全なパスを入力してください。バッチファイルは実行しません。",
                "找不到程序。请输入 .exe 文件的完整路径。不运行批处理文件。",
            ],
            ProgramError::TooLong => [
                "실행 인수가 너무 깁니다.",
                "The arguments are too long.",
                "引数が長すぎます。",
                "运行参数过长。",
            ],
            ProgramError::Start => [
                "프로그램을 시작하지 못했습니다.",
                "The program could not be started.",
                "プログラムを開始できませんでした。",
                "无法启动程序。",
            ],
            ProgramError::TimedOut => [
                "제한 시간 안에 끝나지 않아 프로그램을 끝냈습니다.",
                "The program did not finish in time and was stopped.",
                "制限時間内に終わらなかったため、プログラムを終了しました。",
                "程序未在时限内完成，已将其结束。",
            ],
            ProgramError::Failed(said) => {
                let texts = [
                    "프로그램이 오류로 끝났습니다.",
                    "The program ended with an error.",
                    "プログラムがエラーで終了しました。",
                    "程序因错误而结束。",
                ];
                return format!("{} {said}", pick(lang, texts)).trim_end().to_string();
            }
            ProgramError::SignedOut => [
                "로그인되어 있지 않습니다. [로그인]을 누르세요.",
                "You are not signed in. Press [Sign in].",
                "ログインしていません。[ログイン] を押してください。",
                "尚未登录。请按 [登录]。",
            ],
            ProgramError::NoCommand => [
                "이 연결 파일에 그 명령이 없습니다.",
                "The connection file has no command for this.",
                "この接続ファイルにそのコマンドがありません。",
                "此连接文件中没有该命令。",
            ],
        };
        pick(lang, texts)
    }
}

impl AddressError {
    pub fn text(self, lang: UiLang) -> String {
        let texts = match self {
            AddressError::Invalid => CHECK_ADDRESS,
            AddressError::RemoteHttp => [
                "다른 PC에는 HTTPS 주소가 필요합니다.",
                "Another PC needs an HTTPS address.",
                "ほかの PC には HTTPS のアドレスが必要です。",
                "连接其他电脑需要 HTTPS 地址。",
            ],
        };
        pick(lang, texts)
    }
}

impl LoadError {
    pub fn text(self, lang: UiLang) -> String {
        let texts = match self {
            LoadError::Missing => [
                "설정 파일이 없습니다.",
                "The settings file does not exist.",
                "設定ファイルがありません。",
                "设置文件不存在。",
            ],
            LoadError::File(FileIssue::WriteFailed) => [
                "설정을 저장하지 못했습니다. 이전 설정을 유지합니다.",
                "The settings could not be saved. The previous settings stay in effect.",
                "設定を保存できませんでした。以前の設定を使い続けます。",
                "无法保存设置。将继续使用之前的设置。",
            ],
            LoadError::File(FileIssue::TooLarge) => [
                "설정이 허용 크기를 넘습니다. 파일은 그대로 두었습니다.",
                "The settings are larger than allowed. The file was left as it was.",
                "設定が許容サイズを超えています。ファイルはそのままです。",
                "设置超过允许的大小。文件保持原样。",
            ],
            LoadError::File(FileIssue::Changed | FileIssue::Deleted) => [
                "다른 프로그램이 설정 파일을 바꿔 저장하지 않았습니다. 다시 시도하세요.",
                "Another program changed the settings file, so nothing was saved. Try again.",
                "ほかのプログラムが設定ファイルを変更したため保存しませんでした。もう一度お試しください。",
                "其他程序更改了设置文件，因此未保存。请重试。",
            ],
            LoadError::File(FileIssue::Unfinished) => [
                "설정 저장을 마치지 못했습니다. 앱을 끝내고 %LOCALAPPDATA%\\whathis의 settings.json과 .whathis-kept 파일의 내용과 권한을 확인해 맞는 것을 settings.json으로 두고 다시 시작하세요.",
                "Saving the settings did not finish. Exit, check the content and permissions of settings.json and the .whathis-kept files in %LOCALAPPDATA%\\whathis, name the right one settings.json, and restart.",
                "設定の保存を完了できませんでした。終了して %LOCALAPPDATA%\\whathis の settings.json と .whathis-kept ファイルの内容と権限を確認し、正しい方を settings.json にして再起動してください。",
                "设置保存未完成。请退出应用，在 %LOCALAPPDATA%\\whathis 中检查 settings.json 和 .whathis-kept 文件的内容和访问权限。将正确的文件命名为 settings.json 后重新启动。",
            ],
            LoadError::NewerVersion => [
                "더 새로운 whathis가 저장한 설정입니다. 파일은 그대로 두었습니다. 최신 버전을 쓰거나 파일을 다른 곳으로 옮긴 뒤 다시 시작하세요.",
                "These settings were saved by a newer whathis. The file was left as it was. Use the newer version, or move the file away and restart.",
                "より新しい whathis が保存した設定です。ファイルはそのままです。最新版を使うか、ファイルを別の場所に移して再起動してください。",
                "此设置由更新版本的 whathis 保存。文件保持原样。请使用最新版本，或将文件移走后重新启动。",
            ],
            LoadError::File(FileIssue::Unreadable | FileIssue::Linked) | LoadError::Corrupt => [
                "설정 파일을 읽을 수 없습니다. 파일은 그대로 두었습니다. 파일을 고치거나 다른 곳으로 옮긴 뒤 다시 시작하세요.",
                "The settings file cannot be read. It was left as it was. Fix the file or move it away, then restart.",
                "設定ファイルを読み取れません。ファイルはそのままです。ファイルを直すか別の場所に移して再起動してください。",
                "无法读取设置文件。文件保持原样。请修复文件或将其移走，然后重新启动。",
            ],
        };
        pick(lang, texts)
    }
}

impl StoreError {
    pub fn text(self, lang: UiLang) -> String {
        let texts = match self {
            // 키 파일은 한 번에 덮어쓰므로 `Unfinished`는 생기지 않는다.
            StoreError::File(FileIssue::WriteFailed | FileIssue::Unfinished)
            | StoreError::ProtectFailed => [
                "키 파일을 바꾸지 못했습니다. 저장된 키는 그대로입니다. 잠시 뒤 다시 시도하세요.",
                "The key file could not be changed. The saved keys are as they were. Try again in a moment.",
                "キーのファイルを変更できませんでした。保存したキーはそのままです。しばらくしてからお試しください。",
                "无法更改密钥文件。已保存的密钥保持不变。请稍后重试。",
            ],
            StoreError::SettingsNotSaved => [
                "설정을 저장하지 못해 새 키를 넣지 않았습니다. 저장된 키는 그대로입니다. 잠시 뒤 다시 시도하세요.",
                "The settings could not be saved, so the new key was not added. The saved keys are as they were. Try again in a moment.",
                "設定を保存できないため、新しいキーは追加していません。保存したキーはそのままです。しばらくしてからお試しください。",
                "无法保存设置，因此未添加新密钥。已保存的密钥保持不变。请稍后重试。",
            ],
            StoreError::NewKeyLeft => [
                "새 키를 쓰도록 바꾸지 못했지만 키 파일에는 새 키가 남아 있습니다. 잠시 뒤 [키 저장]을 다시 누르세요.",
                "The new key is not in use, but it is still in the key file. Press [Save key] again in a moment.",
                "新しいキーに切り替えられませんでしたが、キーのファイルには残っています。しばらくしてから [キーを保存] をもう一度押してください。",
                "未能换用新密钥，但它仍留在密钥文件中。请稍后再次按 [保存密钥]。",
            ],
            StoreError::RefLeft => [
                "키는 지웠지만 설정을 저장하지 못해 전송을 잠갔습니다. 잠시 뒤 [키 지우기]를 다시 누르세요.",
                "The key was deleted, but the settings could not be saved, so sending is locked. Press [Delete key] again in a moment.",
                "キーは削除しましたが、設定を保存できないため送信を止めています。しばらくしてから [キーを削除] をもう一度押してください。",
                "密钥已删除，但无法保存设置，因此已锁定发送。请稍后再次按 [删除密钥]。",
            ],
            StoreError::OldKeyLeft => [
                "새 키로 바꿨지만 이전 키를 지우지 못했습니다. 키를 다시 저장하세요.",
                "The new key is in use, but the old key could not be deleted. Save the key again.",
                "新しいキーに替えましたが、以前のキーを削除できませんでした。もう一度キーを保存してください。",
                "已换用新密钥，但无法删除旧密钥。请再次保存密钥。",
            ],
            StoreError::File(FileIssue::TooLarge) => [
                "키 저장소가 허용 크기를 넘습니다. 파일은 그대로 두었습니다.",
                "The key store is larger than allowed. The file was left as it was.",
                "キーの保管ファイルが許容サイズを超えています。ファイルはそのままです。",
                "密钥存储超过允许的大小。文件保持原样。",
            ],
            StoreError::File(FileIssue::Changed | FileIssue::Deleted) => [
                "다른 프로그램이 키 파일을 바꿔 저장하지 않았습니다. 다시 시도하세요.",
                "Another program changed the key file, so nothing was saved. Try again.",
                "ほかのプログラムがキーのファイルを変更したため保存しませんでした。もう一度お試しください。",
                "其他程序更改了密钥文件，因此未保存。请重试。",
            ],
            StoreError::NewerVersion => [
                "더 새로운 whathis가 저장한 키 파일입니다. 파일은 그대로 두었습니다.",
                "This key file was saved by a newer whathis. The file was left as it was.",
                "より新しい whathis が保存したキーのファイルです。ファイルはそのままです。",
                "此密钥文件由更新版本的 whathis 保存。文件保持原样。",
            ],
            StoreError::File(FileIssue::Unreadable) => [
                "지금은 키 파일을 읽을 수 없습니다. 다른 프로그램이 쓰고 있을 수 있습니다. 잠시 뒤 다시 시도하세요.",
                "The key file cannot be read right now. Another program may be using it. Try again in a moment.",
                "今はキーのファイルを読み取れません。ほかのプログラムが使っている可能性があります。しばらくしてからお試しください。",
                "暂时无法读取密钥文件。可能有其他程序正在使用。请稍后重试。",
            ],
            StoreError::Undecryptable | StoreError::Corrupt => [
                "저장한 키를 열 수 없어 잠갔습니다. 설정의 [키 지우기]를 누르면 풀 수 있습니다.",
                "The saved key cannot be opened, so it is locked. Press [Delete key] in Settings to unlock.",
                "保存したキーを開けないためロックしました。設定の [キーを削除] を押すと解除できます。",
                "无法打开已保存的密钥，因此已锁定。在设置中按 [删除密钥] 可以解除。",
            ],
            StoreError::NotMoved => [
                "열 수 없는 키 파일을 옮기지 못했습니다. 바꾼 것은 없습니다. 잠시 뒤 다시 시도하세요.",
                "The key file that cannot be opened could not be moved. Nothing was changed. Try again in a moment.",
                "開けないキーのファイルを移動できませんでした。何も変更していません。しばらくしてからお試しください。",
                "无法移动打不开的密钥文件。未作任何更改。请稍后重试。",
            ],
            StoreError::MovedNotSaved(n) => {
                let texts = [
                    "열 수 없는 키 파일을 {file}(으)로 옮겼지만 설정을 저장하지 못했습니다. 키를 저장한 연결마다 [키 지우기]를 다시 누르세요.",
                    "The key file was moved to {file}, but the settings could not be saved. Press [Delete key] again for each connection that has a key.",
                    "キーのファイルを {file} に移動しましたが、設定を保存できませんでした。キーを保存した接続ごとに [キーを削除] をもう一度押してください。",
                    "密钥文件已移到 {file}，但无法保存设置。请在每个保存过密钥的连接中再次按 [删除密钥]。",
                ];
                return pick(lang, texts).replace("{file}", &kept_name(CREDENTIALS_FILE, n));
            }
            StoreError::File(FileIssue::Linked) => [
                "저장한 키를 열 수 없어 잠갔습니다. 파일은 그대로 두었습니다.",
                "The saved key cannot be opened, so it is locked. The file was left as it was.",
                "保存したキーを開けないためロックしました。ファイルはそのままです。",
                "无法打开已保存的密钥，因此已锁定。文件保持原样。",
            ],
        };
        pick(lang, texts)
    }
}

impl StateError {
    pub fn text(self, lang: UiLang) -> String {
        let texts = match self {
            StateError::NoFolder => [
                "사용자 설정 폴더를 열 수 없습니다.",
                "The user settings folder cannot be opened.",
                "ユーザー設定フォルダーを開けません。",
                "无法打开用户设置文件夹。",
            ],
            StateError::Linked => [
                "설정 폴더가 다른 위치로 연결되어 있어 사용하지 않습니다.",
                "The settings folder is linked to another location, so it is not used.",
                "設定フォルダーが別の場所にリンクされているため使いません。",
                "设置文件夹链接到其他位置，因此不使用。",
            ],
            StateError::AnotherInstance => [
                "whathis가 이미 시스템 트레이에서 실행 중입니다.",
                "whathis is already running in the system tray.",
                "whathis はすでにシステムトレイで実行中です。",
                "whathis 已在系统托盘中运行。",
            ],
            StateError::LockFailed => [
                "설정 폴더를 잠글 수 없어 시작하지 않습니다.",
                "The settings folder cannot be locked, so whathis will not start.",
                "設定フォルダーをロックできないため起動しません。",
                "无法锁定设置文件夹，因此不会启动。",
            ],
        };
        pick(lang, texts)
    }
}

impl TransportError {
    pub fn text(self, lang: UiLang) -> String {
        let texts = match self {
            TransportError::Cancelled => [
                "요청이 취소되었습니다.",
                "The request was cancelled.",
                "要求を取り消しました。",
                "请求已取消。",
            ],
            TransportError::Blocked => [
                "요청을 보내지 않았습니다. 연결 설정을 확인하세요.",
                "The request was not sent. Check the connection settings.",
                "要求を送信しませんでした。接続設定を確認してください。",
                "未发送请求。请检查连接设置。",
            ],
            TransportError::Connect => [
                "서버에 연결할 수 없습니다. 서버가 실행 중인지 확인하세요.",
                "Could not connect to the server. Check that it is running.",
                "サーバーに接続できません。サーバーが動いているか確認してください。",
                "无法连接到服务器。请确认服务器正在运行。",
            ],
            TransportError::Certificate => [
                "서버 인증서를 확인할 수 없어 보내지 않았습니다.",
                "Nothing was sent because the server certificate could not be verified.",
                "サーバー証明書を確認できないため送信しませんでした。",
                "无法验证服务器证书，因此未发送。",
            ],
            TransportError::Timeout => [
                "서버 응답 시간이 초과되었습니다.",
                "The server took too long to respond.",
                "サーバーの応答が時間切れになりました。",
                "服务器响应超时。",
            ],
            TransportError::Redirected => [
                "서버가 다른 주소로 이동시켜 중단했습니다.",
                "Stopped because the server redirected to another address.",
                "サーバーが別のアドレスに転送したため中止しました。",
                "服务器重定向到其他地址，因此已中止。",
            ],
            TransportError::TooLarge => [
                "데이터가 허용 크기를 넘었습니다.",
                "The data is larger than allowed.",
                "データが許容サイズを超えました。",
                "数据超过允许的大小。",
            ],
            TransportError::Network => [
                "서버와의 연결이 끊어졌습니다.",
                "The connection to the server was lost.",
                "サーバーとの接続が切れました。",
                "与服务器的连接已断开。",
            ],
        };
        pick(lang, texts)
    }
}

impl AnswerError {
    fn text(self, lang: UiLang) -> String {
        let texts = match self {
            AnswerError::Stream(StreamError::Transport(e)) => return e.text(lang),
            AnswerError::LengthLimit => [
                "응답 길이 한도에 도달했습니다. 질문이나 이전 대화를 줄여 주세요.",
                "The answer reached its length limit. Shorten the question or start a new conversation.",
                "応答の長さの上限に達しました。質問や以前の会話を短くしてください。",
                "已达到回答长度上限。请缩短问题或之前的对话。",
            ],
            AnswerError::Empty => [
                "표시할 답변이 없습니다. 모델의 출력 설정을 확인하세요.",
                "There is no answer to show. Check the model's output settings.",
                "表示できる回答がありません。モデルの出力設定を確認してください。",
                "没有可显示的回答。请检查模型的输出设置。",
            ],
            AnswerError::Filtered => [
                "서버의 내용 필터가 답변을 중단했습니다.",
                "The server's content filter stopped the answer.",
                "サーバーのコンテンツフィルターが回答を止めました。",
                "服务器的内容过滤器中止了回答。",
            ],
            AnswerError::UnsupportedFinish => [
                "이 앱이 지원하지 않는 방식으로 답변이 끝났습니다.",
                "The answer ended in a way this app does not support.",
                "このアプリが対応していない方法で回答が終わりました。",
                "回答以本应用不支持的方式结束。",
            ],
            AnswerError::Stream(StreamError::TooLarge) => [
                "답변이 허용 크기를 넘었습니다.",
                "The answer is larger than allowed.",
                "回答が許容サイズを超えました。",
                "回答超过允许的大小。",
            ],
            AnswerError::Server => [
                "서버가 답변 도중 오류를 알렸습니다.",
                "The server reported an error during the answer.",
                "回答の途中でサーバーがエラーを知らせました。",
                "服务器在回答过程中报告了错误。",
            ],
            AnswerError::Stream(_)
            | AnswerError::Malformed
            | AnswerError::Contradiction
            | AnswerError::Incomplete => [
                "답변이 완성되지 않았습니다. 다시 시도하세요.",
                "The answer was not completed. Try again.",
                "回答が完成しませんでした。もう一度お試しください。",
                "回答未完成。请重试。",
            ],
        };
        pick(lang, texts)
    }
}
