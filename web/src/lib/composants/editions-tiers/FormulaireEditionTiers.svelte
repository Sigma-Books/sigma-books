<!--
	Choix de l'édition de tiers et de ses filtres. Les contrôles ne sont qu'un confort : le serveur
	valide toujours (400 `requete_invalide`, 422 `bornes_invalides`). Champs vides : valeurs par
	défaut du serveur (jour du dossier, bornes 30-60-90 du serveur, exercice qui contient la période,
	mode définitif). Choix Sigma : une page, un formulaire par édition, comme les éditions de L2.
-->
<script lang="ts">
	import {
		CONTENUS_RELEVE,
		messageFiltreTiers,
		NATURES_EDITION_TIERS,
		verifierFiltreTiers,
		type FiltreTiers,
		type NatureEditionTiers
	} from '#lib/api/editions-tiers.ts';
	import { FORMATS_BALANCE, LISTE_MAX } from '#lib/api/editions.ts';
	import type { Exercice, Journal } from '#lib/api/referentiel.ts';
	import { afficherDate } from '#lib/dates.ts';
	import { libelleFormat } from '#lib/editions-affichage.ts';
	import { libelleEditionTiers, libelleTiers, type Annuaire } from '#lib/editions-tiers.ts';
	import { traduire } from '#lib/i18n/index.ts';
	import type { Regional } from '#lib/regional.ts';
	import '#lib/styles/editions.css';

	interface Props {
		nature: NatureEditionTiers;
		filtre: FiltreTiers;
		regional: Regional;
		exercices: Exercice[];
		journaux: Journal[];
		/** Tiers du dossier (identifiants à envoyer, libellés à afficher). */
		identifiantsTiers: string[];
		annuaire: Annuaire;
		enCours: boolean;
		surAfficher: () => void;
	}

	let {
		nature = $bindable(),
		filtre = $bindable(),
		regional,
		exercices,
		journaux,
		identifiantsTiers,
		annuaire,
		enCours,
		surAfficher
	}: Props = $props();

	let tentative = $state(false);
	const problemes = $derived(verifierFiltreTiers(filtre, nature));
	const parDate = $derived(
		nature === 'balance-agee' || (nature === 'releve' && filtre.contenu === 'ouvertes')
	);

	function soumettre(evenement: SubmitEvent): void {
		evenement.preventDefault();
		tentative = true;
		if (problemes.length === 0) surAfficher();
	}
</script>

<form onsubmit={soumettre} novalidate aria-label="Filtres de l’édition de tiers">
	<fieldset class="groupe">
		<legend>Édition</legend>
		<div class="choix">
			{#each NATURES_EDITION_TIERS as n (n)}
				<label>
					<input type="radio" name="nature-tiers" value={n} bind:group={nature} />
					{libelleEditionTiers(n)}
				</label>
			{/each}
		</div>
	</fieldset>

	{#if nature === 'releve'}
		<div class="grille-filtre">
			<div class="champ">
				<label for="ft-releve">Tiers du relevé</label>
				<select id="ft-releve" bind:value={filtre.tiersReleve}>
					<option value="">— Choisir un tiers —</option>
					{#each identifiantsTiers as id (id)}
						<option value={id}>{libelleTiers(id, annuaire)}</option>
					{/each}
				</select>
			</div>
		</div>
		<fieldset class="groupe">
			<legend>Contenu du relevé</legend>
			<div class="choix">
				{#each CONTENUS_RELEVE as c (c)}
					<label>
						<input type="radio" name="contenu-releve" value={c} bind:group={filtre.contenu} />
						{traduire(`edition_tiers.contenu.${c}`)}
					</label>
				{/each}
			</div>
		</fieldset>
	{/if}

	<div class="grille-filtre">
		{#if parDate}
			<div class="champ">
				<label for="ft-date">Date de l’édition (facultatif)</label>
				<input id="ft-date" type="date" bind:value={filtre.date} aria-describedby="aide-date" />
				<span class="aide" id="aide-date">Vide : jour du dossier, dans son fuseau.</span>
			</div>
		{:else}
			<div class="champ">
				<label for="ft-exercice">Exercice</label>
				<select id="ft-exercice" bind:value={filtre.exercice}>
					<option value="">Par défaut</option>
					{#each exercices as e (e.id)}
						<option value={e.code}>
							{e.code} ({afficherDate(e.debut, regional)} au {afficherDate(e.fin, regional)})
						</option>
					{/each}
				</select>
			</div>
			<div class="champ">
				<label for="ft-du">Du (facultatif)</label>
				<input id="ft-du" type="date" bind:value={filtre.du} />
			</div>
			<div class="champ">
				<label for="ft-au">Au (facultatif)</label>
				<input id="ft-au" type="date" bind:value={filtre.au} />
			</div>
		{/if}
		{#if nature === 'balance-agee'}
			<div class="champ">
				<label for="ft-bornes">Bornes des tranches, en jours (facultatif)</label>
				<input
					id="ft-bornes"
					type="text"
					inputmode="numeric"
					bind:value={filtre.bornes}
					aria-describedby="aide-bornes"
					autocomplete="off"
				/>
				<span class="aide" id="aide-bornes">
					Vide : bornes par défaut du serveur (affichées avec le résultat). Le serveur contrôle les
					bornes saisies et refuse celles qui ne conviennent pas.
				</span>
			</div>
		{/if}
		<div class="champ">
			<label for="ft-comptes">Comptes collectifs (facultatif)</label>
			<input
				id="ft-comptes"
				type="text"
				bind:value={filtre.comptes}
				placeholder={traduire('filtre.comptes_exemple')}
				aria-describedby="aide-ft-comptes"
				autocomplete="off"
			/>
			<span class="aide" id="aide-ft-comptes">
				Numéros séparés par des virgules ({LISTE_MAX} au plus).
			</span>
		</div>
		{#if !parDate}
			<div class="champ">
				<label for="ft-journaux">Journaux (facultatif)</label>
				<input
					id="ft-journaux"
					type="text"
					bind:value={filtre.journaux}
					placeholder={journaux
						.slice(0, 3)
						.map((j) => j.code)
						.join(', ')}
					autocomplete="off"
				/>
			</div>
		{/if}
		{#if nature === 'balance'}
			<div class="champ">
				<label for="ft-format">Format de la balance</label>
				<select id="ft-format" bind:value={filtre.format}>
					{#each FORMATS_BALANCE as f (f)}
						<option value={f}>{libelleFormat(f)}</option>
					{/each}
				</select>
			</div>
		{/if}
		{#if nature !== 'releve'}
			<div class="champ">
				<label for="ft-tiers">Tiers (facultatif)</label>
				<select
					id="ft-tiers"
					multiple
					size="5"
					bind:value={filtre.tiers}
					aria-describedby="aide-ft-tiers"
				>
					{#each identifiantsTiers as id (id)}
						<option value={id}>{libelleTiers(id, annuaire)}</option>
					{/each}
				</select>
				<span class="aide" id="aide-ft-tiers">
					Aucun : tous les tiers. Plusieurs tiers : Ctrl ou Cmd + clic ({LISTE_MAX} au plus).
				</span>
			</div>
		{/if}
	</div>

	<fieldset class="groupe">
		<legend>Mode</legend>
		<div class="choix">
			<label>
				<input type="radio" name="mode-tiers" value="definitif" bind:group={filtre.mode} />
				Définitif (écritures validées)
			</label>
			<label>
				<input type="radio" name="mode-tiers" value="provisoire" bind:group={filtre.mode} />
				Provisoire (avec le brouillard équilibré)
			</label>
		</div>
	</fieldset>

	{#if tentative && problemes.length > 0}
		<div class="message message-erreur" role="alert">
			<ul>
				{#each problemes as p (p)}
					<li>{messageFiltreTiers(p)}</li>
				{/each}
			</ul>
		</div>
	{/if}

	<p>
		<button class="bouton" type="submit" disabled={enCours}>
			{enCours ? 'Calcul en cours…' : 'Afficher l’édition'}
		</button>
	</p>
</form>
