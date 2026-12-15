package academy.rawkode.dern.lint

import com.android.tools.lint.client.api.IssueRegistry
import com.android.tools.lint.client.api.Vendor
import com.android.tools.lint.detector.api.CURRENT_API
import com.android.tools.lint.detector.api.Issue

/** Registers Dern's guards with Lint; every Android module of the build runs them. */
class DernIssueRegistry : IssueRegistry() {
    override val issues: List<Issue> = DernIssues.all

    override val api: Int = CURRENT_API

    override val minApi: Int = CURRENT_API

    override val vendor: Vendor = Vendor(
        vendorName = "Dern",
        identifier = "academy.rawkode.dern:lint-rules",
    )
}
