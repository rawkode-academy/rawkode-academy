package academy.rawkode.dern.autofill

import android.app.Activity
import android.os.Bundle
import androidx.fragment.app.FragmentActivity

/** Stub AutofillActivity used when dern-mobile native Rust library is not bundled. */
class AutofillActivity : FragmentActivity() {
    override fun onCreate(savedInstanceState: Bundle?) {
        super.onCreate(savedInstanceState)
        setResult(Activity.RESULT_CANCELED)
        finish()
    }
}
